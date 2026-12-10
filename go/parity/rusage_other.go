// SPDX-License-Identifier: Apache-2.0

//go:build !unix

package parity

import "os"

// peakRSS is not available on this platform.
func peakRSS(*os.ProcessState) int64 { return 0 }
