// SPDX-License-Identifier: Apache-2.0

package read

import (
	"bytes"
	"encoding/binary"
	"errors"
	"strings"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/blob"
	"github.com/shadow-technologies/hollow-native/go/internal/encoding"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// handBlob writes a blob of one type by hand: a header from origin to
// destination, the type's schema and a single-shard payload that body
// writes (and that ends, in a snapshot, with the populated ordinals).
type handBlob struct{ bytes.Buffer }

func (b *handBlob) vint(v int32)  { _ = encoding.WriteVInt(&b.Buffer, v) }
func (b *handBlob) vlong(v int64) { _ = encoding.WriteVLong(&b.Buffer, v) }
func (b *handBlob) be(v any)      { _ = binary.Write(&b.Buffer, binary.BigEndian, v) }
func (b *handBlob) words(w ...uint64) {
	b.vlong(int64(len(w)))
	b.be(w)
}

func writeHandBlob(t *testing.T, origin, destination int64, s schema.Schema, body func(b *handBlob)) []byte {
	t.Helper()
	var schemas bytes.Buffer
	_ = encoding.WriteVInt(&schemas, 1)
	if err := schema.WriteBinary(&schemas, s); err != nil {
		t.Fatal(err)
	}
	var b handBlob
	b.be(int32(blob.HeaderVersion))
	b.be(origin)
	b.be(destination)
	b.vint(int32(schemas.Len() + 1))
	b.Write(schemas.Bytes())
	b.vint(0)       // forward-compatibility envelope
	b.be(uint16(0)) // header tags
	b.vint(1)       // types
	if err := schema.WriteBinary(&b, s); err != nil {
		t.Fatal(err)
	}
	b.vint(0) // one shard, written before sharding existed
	body(&b)
	return b.Bytes()
}

// oneEmptyRecordSnapshot is a snapshot of one empty set or map, whose
// element (key) ordinals are width bits wide.
func oneEmptyRecordSnapshot(t *testing.T, s schema.Schema, width int32) []byte {
	return writeHandBlob(t, 0, 1, s, func(b *handBlob) {
		b.vint(0) // max ordinal
		b.vint(1) // pointer bits
		b.vint(1) // size bits
		b.vint(width)
		if s.Kind == schema.MapKind {
			b.vint(1) // value bits
		}
		b.vlong(1)            // total buckets
		b.words(1)            // ends at bucket 1, size 0
		b.words(1<<width - 1) // the bucket is empty (value 0)
		b.be(int32(1))        // populated: ordinal 0
		b.be(uint64(1))
	})
}

// A set element or map key width of 0 makes the empty-bucket marker 0, so
// every bucket reads as empty, and the buckets turn into entries once a
// later delta or reshard widens the field. Java never writes it (its widths
// are at least 1): a blob that declares it is corrupt, in a snapshot as in
// a delta.
func TestASetElementOrMapKeyWidthOfZeroIsRefused(t *testing.T) {
	refused := func(err error, what string) {
		t.Helper()
		if !errors.Is(err, ErrCorrupt) || !strings.Contains(err.Error(), "width of 0") {
			t.Errorf("%s: error %v, want ErrCorrupt for a width of 0", what, err)
		}
	}
	for _, s := range []schema.Schema{
		mustSchema(schema.Set("S", "A")),
		mustSchema(schema.Map("M", "A", "A")),
	} {
		_, err := ReadSnapshot(bytes.NewReader(oneEmptyRecordSnapshot(t, s, 0)))
		refused(err, s.Name+" snapshot")

		state, err := ReadSnapshot(bytes.NewReader(oneEmptyRecordSnapshot(t, s, 1)))
		if err != nil {
			t.Fatalf("%s: a width of 1: %v", s.Name, err)
		}
		delta := writeHandBlob(t, 1, 2, s, func(b *handBlob) {
			b.vint(0)  // max ordinal
			b.vlong(0) // removes nothing
			b.vlong(0) // adds nothing
			b.vint(2)  // pointer bits
			b.vint(1)  // size bits
			b.vint(0)  // element (key) bits
			if s.Kind == schema.MapKind {
				b.vint(1) // value bits
			}
			b.vlong(2) // total buckets
			b.words()  // no headers
			b.words()  // no buckets
		})
		refused(state.ApplyDelta(bytes.NewReader(delta)), s.Name+" delta")
	}
}

func mustSchema(s schema.Schema, err error) schema.Schema {
	if err != nil {
		panic(err)
	}
	return s
}

func TestSetAndMapSizeCannotExceedBucketSpan(t *testing.T) {
	for _, s := range []schema.Schema{
		mustSchema(schema.Set("S", "A")),
		mustSchema(schema.Map("M", "A", "A")),
	} {
		records := func(b *handBlob, total int64) {
			b.vint(2) // pointer bits
			b.vint(2) // size bits
			b.vint(1) // element (key) bits
			if s.Kind == schema.MapKind {
				b.vint(1) // value bits
			}
			b.vlong(total)
			// The second record claims two entries. Only one of the
			// two buckets belongs to it.
			b.words(0xa1) // end 1, size 0, then end 2, size 2
			b.words(1)    // empty bucket, then key 0
		}
		snapshot := writeHandBlob(t, 0, 1, s, func(b *handBlob) {
			b.vint(1)
			records(b, 2)
			b.be(int32(1))
			b.be(uint64(3))
		})
		if _, err := ReadSnapshot(bytes.NewReader(snapshot)); !errors.Is(err, ErrCorrupt) {
			t.Errorf("%s snapshot: got %v, want ErrCorrupt", s.Name, err)
		}
		state, err := ReadSnapshot(bytes.NewReader(oneEmptyRecordSnapshot(t, s, 1)))
		if err != nil {
			t.Fatal(err)
		}
		delta := writeHandBlob(t, 1, 2, s, func(b *handBlob) {
			b.vint(2)
			b.vlong(0) // no removals
			b.vlong(2) // two gap-encoded additions, ordinals 1 and 2
			b.vint(1)
			b.vint(1)
			records(b, 3) // includes the existing record's bucket
		})
		if err := state.ApplyDelta(bytes.NewReader(delta)); !errors.Is(err, ErrCorrupt) {
			t.Errorf("%s delta: got %v, want ErrCorrupt", s.Name, err)
		}
		if state.Header.DestRandomizedTag != 1 || state.Types[0].PopulatedOrdinals().Len() != 1 {
			t.Errorf("%s: failed delta modified the state", s.Name)
		}
	}
}
