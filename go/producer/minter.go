// SPDX-License-Identifier: Apache-2.0

package producer

import (
	"strconv"
	"sync/atomic"
	"time"
)

var lastVersionTick atomic.Int64

// VersionMinterWithCounter mints versions in Java's format, the UTC time
// as yyyyMMddHHmmss followed by a three-digit counter. Versions increase
// within the process even if the counter fills or the clock moves backwards.
// The timestamp may then run ahead of wall time.
type VersionMinterWithCounter struct{}

// Mint returns a new version.
func (VersionMinterWithCounter) Mint() int64 {
	return mintAt(&lastVersionTick, time.Now().Unix())
}

// Count in Unix milliseconds so carrying past 999 also handles minute,
// day and year boundaries before formatting the UTC timestamp.
func mintAt(last *atomic.Int64, seconds int64) int64 {
	for {
		previous := last.Load()
		tick := max(previous+1, seconds*1000+1)
		if last.CompareAndSwap(previous, tick) {
			stamp := time.UnixMilli(tick).UTC().Format("20060102150405")
			v, _ := strconv.ParseInt(stamp, 10, 64)
			return v*1000 + tick%1000
		}
	}
}
