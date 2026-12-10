// SPDX-License-Identifier: Apache-2.0

package write_test

import (
	"bytes"
	"encoding/binary"
	"math"
	"slices"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/checksum"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// fuzzRecord is the content of one All record, as written.
type fuzzRecord struct {
	i     *int32
	l     *int64
	f     *uint32
	d     *uint64
	b     *bool
	s     *string
	y     []byte
	hasY  bool
	elems []int // list elements, as indexes of earlier records
}

// decodeFuzzRecords turns fuzz input into records: each record reads a
// field mask, then the present fields' values.
func decodeFuzzRecords(data []byte) []fuzzRecord {
	var out []fuzzRecord
	take := func(n int) []byte {
		if len(data) < n {
			data = append(data, make([]byte, n-len(data))...)
		}
		b := data[:n]
		data = data[n:]
		return b
	}
	for len(data) > 0 && len(out) < 64 {
		mask := take(1)[0]
		var r fuzzRecord
		if mask&1 != 0 {
			v := int32(binary.LittleEndian.Uint32(take(4)))
			r.i = &v
		}
		if mask&2 != 0 {
			v := int64(binary.LittleEndian.Uint64(take(8)))
			r.l = &v
		}
		if mask&4 != 0 {
			v := binary.LittleEndian.Uint32(take(4))
			r.f = &v
		}
		if mask&8 != 0 {
			v := binary.LittleEndian.Uint64(take(8))
			r.d = &v
		}
		if mask&16 != 0 {
			v := take(1)[0]&1 == 1
			r.b = &v
		}
		if mask&32 != 0 {
			n := int(take(1)[0] % 24)
			v := string(take(n))
			r.s = &v
		}
		if mask&64 != 0 {
			n := int(take(1)[0] % 24)
			r.y, r.hasY = slices.Clone(take(n)), true
		}
		if mask&128 != 0 && len(out) > 0 {
			n := int(take(1)[0] % 6)
			for range n {
				r.elems = append(r.elems, int(take(1)[0])%len(out))
			}
		}
		out = append(out, r)
	}
	return out
}

// FuzzSnapshotRoundTrip writes fuzzed records, reads the snapshot back with
// go/read, and requires every value to survive (null sentinels and NaN
// canonicalization included). A second cycle with half the records checks
// the delta and reverse delta against the snapshots.
func FuzzSnapshotRoundTrip(f *testing.F) {
	f.Add([]byte{0xff, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 3, 'a', 'b', 'c', 2, 0, 1})
	f.Add([]byte{1, 0, 0, 0, 0x80, 2, 0, 0, 0, 0, 0, 0, 0, 0x80, 4, 1, 0, 0xc0, 0x7f, 8, 1, 0, 0, 0, 0, 0, 0xf8, 0x7f})
	f.Add([]byte{0x80, 0x81, 3, 0, 0, 0})
	f.Fuzz(snapshotRoundTrip())
}

// snapshotRoundTrip is the body of FuzzSnapshotRoundTrip.
func snapshotRoundTrip() func(t *testing.T, data []byte) {
	list := must(schema.List("ListOfAll", "All"))
	return func(t *testing.T, data []byte) {
		recs := decodeFuzzRecords(data)
		e := write.New()
		e.SetTargetMaxTypeShardSize(256)
		if err := e.AddType(allTypes); err != nil {
			t.Fatal(err)
		}
		if err := e.AddType(list); err != nil {
			t.Fatal(err)
		}
		ordinals, lists := addFuzzRecords(t, e, recs, len(recs))
		var snap bytes.Buffer
		if err := e.WriteSnapshot(&snap); err != nil {
			t.Fatal(err)
		}
		state, err := read.ReadSnapshot(bytes.NewReader(snap.Bytes()))
		if err != nil {
			t.Fatalf("ReadSnapshot() error = %v", err)
		}
		all, _ := state.Type("All")
		for i, r := range recs {
			checkFuzzRecord(t, all.Object, ordinals[i], r)
			if lists[i] >= 0 {
				lt, _ := state.Type("ListOfAll")
				var want []int32
				for _, el := range r.elems {
					want = append(want, ordinals[el])
				}
				if got := lt.List.Elements(lists[i]); !slices.Equal(got, want) && len(want) > 0 {
					t.Fatalf("list %d = %v, want %v", i, got, want)
				}
			}
		}
		// Next cycle: every other record.
		e.PrepareForNextCycle()
		var kept []fuzzRecord
		for i, r := range recs {
			if i%2 == 0 {
				r.elems = nil
				kept = append(kept, r)
			}
		}
		addFuzzRecords(t, e, kept, len(kept))
		next := snapshot(t, e)
		before := checksum.ForEngine(state)
		var delta, reverse bytes.Buffer
		if err := e.WriteDelta(&delta); err != nil {
			t.Fatal(err)
		}
		if err := e.WriteReverseDelta(&reverse); err != nil {
			t.Fatal(err)
		}
		if err := state.ApplyDelta(&delta); err != nil {
			t.Fatalf("ApplyDelta() error = %v", err)
		}
		if checksum.ForEngine(state) != checksum.ForEngine(*next) {
			t.Fatalf("delta does not lead to the snapshot")
		}
		if err := state.ApplyDelta(&reverse); err != nil {
			t.Fatalf("apply reverse delta: %v", err)
		}
		if checksum.ForEngine(state) != before {
			t.Fatalf("reverse delta does not lead back")
		}
	}
}

func addFuzzRecords(t *testing.T, e *write.Engine, recs []fuzzRecord, n int) (ordinals, lists []int32) {
	r, err := e.NewObjectRecord("All")
	if err != nil {
		t.Fatal(err)
	}
	for _, rec := range recs[:n] {
		r.Reset()
		if rec.i != nil {
			r.SetInt("i", *rec.i)
		}
		if rec.l != nil {
			r.SetLong("l", *rec.l)
		}
		if rec.f != nil {
			r.SetFloat("f", math.Float32frombits(*rec.f))
		}
		if rec.d != nil {
			r.SetDouble("d", math.Float64frombits(*rec.d))
		}
		if rec.b != nil {
			r.SetBoolean("b", *rec.b)
		}
		if rec.s != nil {
			r.SetString("s", *rec.s)
		}
		if rec.hasY {
			r.SetBytes("y", append([]byte{}, rec.y...))
		}
		if len(ordinals) > 0 {
			r.SetReference("r", ordinals[len(ordinals)-1])
		}
		o, err := e.AddObject(r)
		if err != nil {
			t.Fatal(err)
		}
		ordinals = append(ordinals, o)
		l := int32(-1)
		if len(rec.elems) > 0 {
			var refs []write.Ref
			for _, el := range rec.elems {
				refs = append(refs, write.Ref(ordinals[el]))
			}
			if l, err = e.AddList("ListOfAll", refs); err != nil {
				t.Fatal(err)
			}
		}
		lists = append(lists, l)
	}
	return ordinals, lists
}

func checkFuzzRecord(t *testing.T, o *read.ObjectState, ordinal int32, r fuzzRecord) {
	t.Helper()
	if v, ok := o.ReadInt(ordinal, "i"); (r.i == nil || *r.i == math.MinInt32) != !ok || (ok && v != *r.i) {
		t.Fatalf("int = %d (%t), wrote %v", v, ok, r.i)
	}
	if v, ok := o.ReadLong(ordinal, "l"); (r.l == nil || *r.l == math.MinInt64) != !ok || (ok && v != *r.l) {
		t.Fatalf("long = %d (%t), wrote %v", v, ok, r.l)
	}
	if v, ok := o.ReadFloat(ordinal, "f"); ok != (r.f != nil) {
		t.Fatalf("float present %t, wrote %v", ok, r.f)
	} else if ok {
		want := math.Float32frombits(*r.f)
		if math.IsNaN(float64(want)) {
			if math.Float32bits(v) != 0x7fc00000 {
				t.Fatalf("NaN float stored as %#x", math.Float32bits(v))
			}
		} else if math.Float32bits(v) != *r.f {
			t.Fatalf("float = %#x, wrote %#x", math.Float32bits(v), *r.f)
		}
	}
	if v, ok := o.ReadDouble(ordinal, "d"); ok != (r.d != nil) {
		t.Fatalf("double present %t, wrote %v", ok, r.d)
	} else if ok {
		want := math.Float64frombits(*r.d)
		if math.IsNaN(want) {
			if math.Float64bits(v) != 0x7ff8000000000000 {
				t.Fatalf("NaN double stored as %#x", math.Float64bits(v))
			}
		} else if math.Float64bits(v) != *r.d {
			t.Fatalf("double = %#x, wrote %#x", math.Float64bits(v), *r.d)
		}
	}
	if v, ok := o.ReadBool(ordinal, "b"); ok != (r.b != nil) || (ok && v != *r.b) {
		t.Fatalf("boolean = %t (%t), wrote %v", v, ok, r.b)
	}
	if v, ok := o.ReadString(ordinal, "s"); ok != (r.s != nil) || (ok && v != *r.s && validUTF16Equal(v, *r.s)) {
		t.Fatalf("string = %q (%t), wrote %v", v, ok, r.s)
	}
	if v, ok := o.ReadBytes(ordinal, "y"); ok != r.hasY || (ok && !bytes.Equal(v, r.y)) {
		t.Fatalf("bytes = %x (%t), wrote %x", v, ok, r.y)
	}
}

// validUTF16Equal reports whether a string that did not round-trip byte
// for byte should have: Hollow strings are UTF-16, so invalid UTF-8 cannot
// survive, and only valid input must.
func validUTF16Equal(_, wrote string) bool {
	for _, r := range wrote {
		if r == 0xfffd {
			return false
		}
	}
	return true
}
