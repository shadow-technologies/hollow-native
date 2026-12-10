// SPDX-License-Identifier: Apache-2.0

package consumer

import (
	"context"
	"fmt"
	"io"
	"math"

	"github.com/shadow-technologies/hollow-native/go/blob"
)

const (
	// VersionNone is Hollow's VERSION_NONE: no version, as reported by a
	// consumer that has loaded nothing, and the FromVersion of a snapshot.
	VersionNone int64 = math.MinInt64
	// VersionLatest is Hollow's VERSION_LATEST. Refreshing to it moves to the
	// newest version the blob store can reach.
	VersionLatest int64 = math.MaxInt64
)

// BlobRetriever finds and opens the blobs of a Hollow blob store. It is
// Java's HollowConsumer.BlobRetriever: each lookup reports the blob it found,
// or false if the store has none, and OpenBlob opens a blob a lookup
// returned. The consumer plans its updates from the lookups and then opens
// the blobs of the plan one at a time.
//
// Unlike Java's, the delta lookups also receive the version the refresh is
// heading for. A blob store normally holds one delta and one reverse delta
// per version, but it can hold several starting at the same version: a
// producer publishes a cycle's blobs before validating it, so a cycle that
// fails validation leaves blobs to a version that was never announced
// (unless its publisher withdraws them, see producer.Withdrawer), and a
// producer restored to an older version starts a second branch. A
// retriever that sees several candidates must choose with ChooseDelta, so
// that a refresh reaches the requested version whenever the store allows
// it; the consumer never applies a delta that moves past the requested
// version.
//
// A BlobRetriever must be safe for concurrent use.
type BlobRetriever interface {
	// SnapshotBlob returns the snapshot of desiredVersion or, if there is
	// none, the newest snapshot before it.
	SnapshotBlob(ctx context.Context, desiredVersion int64) (Blob, bool, error)
	// DeltaBlob returns a delta that starts at currentVersion. When several
	// do, it returns the one ChooseDelta picks for desiredVersion.
	DeltaBlob(ctx context.Context, currentVersion, desiredVersion int64) (Blob, bool, error)
	// ReverseDeltaBlob returns a reverse delta that starts at
	// currentVersion. When several do, it returns the one ChooseDelta picks
	// for desiredVersion.
	ReverseDeltaBlob(ctx context.Context, currentVersion, desiredVersion int64) (Blob, bool, error)
	// OpenBlob opens the data of b. The caller closes it.
	OpenBlob(ctx context.Context, b Blob) (io.ReadCloser, error)
}

// ChooseDelta picks, among candidate deltas or reverse deltas that start
// at the same version, the one a refresh toward desiredVersion should
// apply, and reports false when candidates is empty:
//
//   - a forward delta: the one with the highest to-version at or below
//     desiredVersion, so that the refresh lands on the requested version
//     when a delta leads there and never moves past it; if every candidate
//     passes desiredVersion, the one with the lowest to-version (which the
//     consumer will not apply).
//   - a reverse delta: the one with the lowest to-version at or above
//     desiredVersion; if every candidate passes below it, the one with the
//     highest to-version, the nearest version below the requested one.
//
// Ties (the same blob listed twice) keep the first. Retrievers call it with
// whatever deltas their store lists for the current version.
func ChooseDelta(candidates []Blob, desiredVersion int64) (Blob, bool) {
	best, found := Blob{}, false
	for _, c := range candidates {
		if !found || betterDelta(c, best, desiredVersion) {
			best, found = c, true
		}
	}
	return best, found
}

// betterDelta reports whether candidate c is preferable to b for a refresh
// toward desired; both start at the same version and have the same kind.
func betterDelta(c, b Blob, desired int64) bool {
	if c.Kind == blob.ReverseDelta {
		cOK, bOK := c.ToVersion >= desired, b.ToVersion >= desired
		switch {
		case cOK != bOK:
			return cOK
		case cOK:
			return c.ToVersion < b.ToVersion
		default:
			return c.ToVersion > b.ToVersion
		}
	}
	cOK, bOK := c.ToVersion <= desired, b.ToVersion <= desired
	switch {
	case cOK != bOK:
		return cOK
	case cOK:
		return c.ToVersion > b.ToVersion
	default:
		return c.ToVersion < b.ToVersion
	}
}

// Blob identifies one transition: Java's HollowConsumer.Blob without its
// data, which BlobRetriever.OpenBlob opens.
type Blob struct {
	Kind        blob.Kind // snapshot, delta or reverse delta
	FromVersion int64     // the version it applies to; VersionNone for a snapshot
	ToVersion   int64     // the version it leads to
}

// SnapshotOf returns the snapshot blob of version.
func SnapshotOf(version int64) Blob {
	return Blob{Kind: blob.Snapshot, FromVersion: VersionNone, ToVersion: version}
}

// DeltaOf returns the delta blob from one version to another: a reverse
// delta when to < from.
func DeltaOf(from, to int64) Blob {
	if to < from {
		return Blob{Kind: blob.ReverseDelta, FromVersion: from, ToVersion: to}
	}
	return Blob{Kind: blob.Delta, FromVersion: from, ToVersion: to}
}

// IsSnapshot reports whether b is a snapshot.
func (b Blob) IsSnapshot() bool { return b.Kind == blob.Snapshot }

// String returns the blob's name in Hollow's filesystem layout.
func (b Blob) String() string { return blob.LocalName(b.Kind, b.FromVersion, b.ToVersion) }

// openBlob opens a located blob through the retriever.
func openBlob(ctx context.Context, r BlobRetriever, b Blob) (io.ReadCloser, error) {
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	rc, err := r.OpenBlob(ctx, b)
	if err != nil {
		return nil, fmt.Errorf("retrieve %s: %w", b, err)
	}
	if rc == nil {
		return nil, fmt.Errorf("retrieve %s: retriever returned no data", b)
	}
	return ctxReadCloser{ctx: ctx, ReadCloser: rc}, nil
}

// ctxReadCloser stops a blob being read once its refresh is cancelled.
// Blobs are read through large buffers, so the check is cheap.
type ctxReadCloser struct {
	ctx context.Context
	io.ReadCloser
}

func (r ctxReadCloser) Read(p []byte) (int, error) {
	if err := r.ctx.Err(); err != nil {
		return 0, err
	}
	return r.ReadCloser.Read(p)
}
