// SPDX-License-Identifier: Apache-2.0

package read

import (
	"bytes"
	"errors"
	"io"
	"math"
	"runtime"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/schema"
)

// A large shard count followed by EOF before the first shard should cost
// only the initial capacity. Reserving even just the max ordinals up front
// would cost 4 MiB per read here.
func TestTruncatedTypeDoesNotReserveAllShards(t *testing.T) {
	const shards = 1 << 20
	for _, s := range []schema.Schema{
		mustSchema(schema.Object("A", []schema.Field{{Name: "id", Type: schema.Int}})),
		mustSchema(schema.Set("S", "A")),
	} {
		maxOnly := func() *input { return newInput(bytes.NewReader([]byte{0})) }
		var before, after runtime.MemStats
		runtime.ReadMemStats(&before)
		_, snapshotErr := readTypeSnapshot(maxOnly(), s, shards, Filter{})
		_, deltaErr := readTypeDelta(maxOnly(), 0, &TypeState{Schema: s}, s, shards)
		runtime.ReadMemStats(&after)
		if !errors.Is(snapshotErr, io.ErrUnexpectedEOF) || !errors.Is(deltaErr, io.ErrUnexpectedEOF) {
			t.Errorf("%s: snapshot %v, delta %v, want unexpected EOF", s.Name, snapshotErr, deltaErr)
		}
		if allocated := after.TotalAlloc - before.TotalAlloc; allocated >= 4<<20 {
			t.Errorf("%s: allocated %d bytes before reading any shards", s.Name, allocated)
		}
	}
}

func TestMaxOrdinalMustLeaveRoomForExclusiveEnd(t *testing.T) {
	s := mustSchema(schema.Set("S", "A"))
	state, err := ReadSnapshot(bytes.NewReader(oneEmptyRecordSnapshot(t, s, 1)))
	if err != nil {
		t.Fatal(err)
	}
	// The max ordinal itself must be refused, before reading any data.
	data := writeHandBlob(t, 1, 2, s, func(b *handBlob) { b.vint(math.MaxInt32) })
	if _, err := ReadSnapshot(bytes.NewReader(data)); !errors.Is(err, ErrCorrupt) {
		t.Errorf("snapshot: got %v, want ErrCorrupt", err)
	}
	if err := state.ApplyDelta(bytes.NewReader(data)); !errors.Is(err, ErrCorrupt) {
		t.Errorf("delta: got %v, want ErrCorrupt", err)
	}
	// Two shards whose local maxima fit can still overflow when joined.
	if err := checkShardBounds(nil, []int32{0, math.MaxInt32 >> 1}); !errors.Is(err, ErrCorrupt) {
		t.Errorf("shards: got %v, want ErrCorrupt", err)
	}
}

func TestDeltaMaxOrdinalBounds(t *testing.T) {
	s := mustSchema(schema.Set("S", "A"))
	state, err := ReadSnapshot(bytes.NewReader(oneEmptyRecordSnapshot(t, s, 1)))
	if err != nil {
		t.Fatal(err)
	}
	delta := func(maxOrdinal int32, remove bool) []byte {
		return writeHandBlob(t, 1, 2, s, func(b *handBlob) {
			b.vint(maxOrdinal)
			if remove {
				b.vlong(1)
				b.vint(0)
			} else {
				b.vlong(0)
			}
			b.vlong(0) // no additions
			b.vint(1)  // pointer, size and element widths
			b.vint(1)
			b.vint(1)
			b.vlong(1)
			b.words()
			b.words()
		})
	}
	// A kept ordinal must fit. Trailing holes require no storage.
	if err := state.ApplyDelta(bytes.NewReader(delta(-1, false))); !errors.Is(err, ErrCorrupt) {
		t.Fatalf("truncated without removal: %v", err)
	}
	withHoles := state
	if err := withHoles.ApplyDelta(bytes.NewReader(delta(1<<20, false))); err != nil {
		t.Fatal(err)
	}
	set := withHoles.Types[0].Set
	if set.MaxOrdinal != 1<<20 || len(set.Populated) != 1 || !set.IsPopulated(0) {
		t.Fatalf("trailing holes: max %d, words %d", set.MaxOrdinal, len(set.Populated))
	}
	// The removed record can still determine the max ordinal (a ghost).
	if err := state.ApplyDelta(bytes.NewReader(delta(0, true))); err != nil {
		t.Fatal(err)
	}
	if state.Types[0].Set.IsPopulated(0) {
		t.Error("removed ordinal still populated")
	}
}

func TestDeltaShardCannotExceedTypeMaxOrdinal(t *testing.T) {
	s := mustSchema(schema.Set("S", "A"))
	state, err := ReadSnapshot(bytes.NewReader(oneEmptyRecordSnapshot(t, s, 1)))
	if err != nil {
		t.Fatal(err)
	}
	var b handBlob
	b.vint(0) // type max ordinal
	for range 2 {
		b.vint(0)  // local 0 in shard 1 maps to global 1, beyond the type
		b.vlong(0) // no removals
		b.vlong(0) // no additions
		b.vint(1)  // pointer, size and element widths
		b.vint(1)
		b.vint(1)
		b.vlong(1)
		b.words()
		b.words()
	}
	if _, err := readTypeDelta(newInput(&b), 0, &state.Types[0], s, 2); !errors.Is(err, ErrCorrupt) {
		t.Errorf("got %v, want ErrCorrupt", err)
	}
}

func TestZeroWidthHeadersAtLargestSupportedOrdinal(t *testing.T) {
	s := mustSchema(schema.List("L", "A"))
	data := writeHandBlob(t, 0, 1, s, func(b *handBlob) {
		b.vint(math.MaxInt32 - 1)
		b.vint(0) // pointer bits
		b.vint(0) // element bits
		b.vlong(0)
		b.words()
		b.words()
		b.be(int32(1))
		b.be(uint64(1))
	})
	state, err := ReadSnapshot(bytes.NewReader(data))
	if err != nil {
		t.Fatal(err)
	}
	if l := state.Types[0].List; !l.IsPopulated(0) || l.Size(0) != 0 {
		t.Error("expected an empty list at ordinal 0")
	}
}

func TestZeroWidthFieldsAtLargestSupportedOrdinal(t *testing.T) {
	s := mustSchema(schema.Object("A", []schema.Field{{Name: "id", Type: schema.Int}, {Name: "s", Type: schema.String}}))
	data := writeHandBlob(t, 0, 1, s, func(b *handBlob) {
		b.vint(math.MaxInt32 - 1)
		b.vint(0) // id bits
		b.vint(0) // s bits
		b.words()
		b.vlong(0) // id bytes
		b.vlong(0) // s bytes
		b.be(int32(1))
		b.be(uint64(1))
	})
	state, err := ReadSnapshotWithFilter(bytes.NewReader(data), IncludeFields("A", "s"))
	if err != nil {
		t.Fatal(err)
	}
	if v, ok := state.Types[0].Object.ReadString(0, "s"); !ok || v != "" {
		t.Errorf("s = %q/%v, want an empty string", v, ok)
	}
}
