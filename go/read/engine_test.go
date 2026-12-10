// SPDX-License-Identifier: Apache-2.0

package read_test

import (
	"bytes"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/checksum"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

func fixture(t testing.TB, name string) []byte {
	t.Helper()
	data, err := os.ReadFile(filepath.Join("..", "testdata", "java-fixtures", "blobs", name))
	if err != nil {
		t.Fatalf("read fixture: %v", err)
	}
	return data
}

func loadSnapshot(t testing.TB, name string, filter *read.Filter) read.Engine {
	t.Helper()
	var (
		engine read.Engine
		err    error
	)
	if filter != nil {
		engine, err = read.ReadSnapshotWithFilter(bytes.NewReader(fixture(t, name)), *filter)
	} else {
		engine, err = read.ReadSnapshot(bytes.NewReader(fixture(t, name)))
	}
	if err != nil {
		t.Fatalf("read %s: %v", name, err)
	}
	return engine
}

// dumpEngine renders every populated record of every type, ordinals and
// header tags included.
func dumpEngine(e read.Engine) string {
	var b strings.Builder
	tags := make([]string, 0, len(e.Header.HeaderTags))
	for k, v := range e.Header.HeaderTags {
		tags = append(tags, k+"="+v)
	}
	sort.Strings(tags)
	fmt.Fprintf(&b, "tags %v\n", tags)
	types := append([]read.TypeState(nil), e.Types...)
	sort.Slice(types, func(i, j int) bool { return types[i].Schema.Name < types[j].Schema.Name })
	for _, t := range types {
		fmt.Fprintf(&b, "type %s shards=%d\n", t.Schema.Name, t.NumShards)
		switch {
		case t.Object != nil:
			for o := range t.Object.Ordinals() {
				fmt.Fprintf(&b, "%d", o)
				for f, field := range t.Schema.Fields {
					b.WriteByte('\t')
					b.WriteString(renderField(t.Object, o, f, field.Type))
				}
				b.WriteByte('\n')
			}
		case t.List != nil:
			for o := range t.List.Ordinals() {
				fmt.Fprintf(&b, "%d %v\n", o, t.List.Elements(o))
			}
		case t.Set != nil:
			for o := range t.Set.Ordinals() {
				fmt.Fprintf(&b, "%d %v\n", o, t.Set.Elements(o))
			}
		case t.Map != nil:
			for o := range t.Map.Ordinals() {
				fmt.Fprintf(&b, "%d %v\n", o, t.Map.Entries(o))
			}
		}
	}
	return b.String()
}

func renderField(o *read.ObjectState, ordinal int32, f int, typ schema.FieldType) string {
	var (
		v  any
		ok bool
	)
	switch typ {
	case schema.Reference:
		v, ok = o.ReadOrdinalByIndex(ordinal, f)
	case schema.Int:
		v, ok = o.ReadIntByIndex(ordinal, f)
	case schema.Long:
		v, ok = o.ReadLongByIndex(ordinal, f)
	case schema.Boolean:
		v, ok = o.ReadBoolByIndex(ordinal, f)
	case schema.Float:
		v, ok = o.ReadFloatByIndex(ordinal, f)
	case schema.Double:
		v, ok = o.ReadDoubleByIndex(ordinal, f)
	case schema.String:
		v, ok = o.ReadStringByIndex(ordinal, f)
	case schema.Bytes:
		v, ok = o.ReadBytesByIndex(ordinal, f)
	}
	if !ok {
		return "~"
	}
	return fmt.Sprintf("%v", v)
}

func TestDeltaAndReverseDeltaReachTheJavaSnapshots(t *testing.T) {
	want1, want2 := loadSnapshot(t, "snapshot-1.bin", nil), loadSnapshot(t, "snapshot-2.bin", nil)

	engine := loadSnapshot(t, "snapshot-1.bin", nil)
	if err := engine.ApplyDelta(bytes.NewReader(fixture(t, "delta-1-2.bin"))); err != nil {
		t.Fatalf("ApplyDelta(1->2) error = %v", err)
	}
	if got, want := dumpEngine(engine), dumpEngine(want2); got != want {
		t.Fatalf("state after delta differs from snapshot 2:\n%s\nwant:\n%s", got, want)
	}
	if got, want := checksum.ForEngine(engine), checksum.ForEngine(want2); got != want {
		t.Fatalf("checksum after delta = %d, snapshot 2 = %d", got, want)
	}
	if engine.Header.DestRandomizedTag != want2.Header.DestRandomizedTag {
		t.Fatalf("header tag after delta = %d, want %d", engine.Header.DestRandomizedTag, want2.Header.DestRandomizedTag)
	}

	if err := engine.ApplyDelta(bytes.NewReader(fixture(t, "reverse-delta-2-1.bin"))); err != nil {
		t.Fatalf("ApplyDelta(2->1) error = %v", err)
	}
	if got, want := dumpEngine(engine), dumpEngine(want1); got != want {
		t.Fatalf("state after reverse delta differs from snapshot 1:\n%s\nwant:\n%s", got, want)
	}
	if got, want := checksum.ForEngine(engine), checksum.ForEngine(want1); got != want {
		t.Fatalf("checksum after reverse delta = %d, snapshot 1 = %d", got, want)
	}
}

func TestApplyDeltaKeepsEarlierViewsUnchanged(t *testing.T) {
	engine := loadSnapshot(t, "snapshot-1.bin", nil)
	before := engine // a copy shares nothing that ApplyDelta modifies
	wantBefore := dumpEngine(before)
	if err := engine.ApplyDelta(bytes.NewReader(fixture(t, "delta-1-2.bin"))); err != nil {
		t.Fatalf("ApplyDelta() error = %v", err)
	}
	if got := dumpEngine(before); got != wantBefore {
		t.Fatalf("earlier copy of the engine changed after ApplyDelta")
	}
	if dumpEngine(engine) == wantBefore {
		t.Fatalf("delta did not change the engine")
	}
}

func TestApplyDeltaRefusesForeignDelta(t *testing.T) {
	engine := loadSnapshot(t, "snapshot-1.bin", nil)
	want := dumpEngine(engine)
	header := engine.Header
	// The reverse delta originates from state 2, not from this state.
	err := engine.ApplyDelta(bytes.NewReader(fixture(t, "reverse-delta-2-1.bin")))
	if !errors.Is(err, read.ErrDeltaMismatch) {
		t.Fatalf("ApplyDelta(foreign) error = %v, want ErrDeltaMismatch", err)
	}
	if got := dumpEngine(engine); got != want || engine.Header.DestRandomizedTag != header.DestRandomizedTag {
		t.Fatalf("refused delta modified the engine")
	}
	// Applying the same delta twice is refused the second time.
	if err := engine.ApplyDelta(bytes.NewReader(fixture(t, "delta-1-2.bin"))); err != nil {
		t.Fatalf("ApplyDelta() error = %v", err)
	}
	if err := engine.ApplyDelta(bytes.NewReader(fixture(t, "delta-1-2.bin"))); !errors.Is(err, read.ErrDeltaMismatch) {
		t.Fatalf("second ApplyDelta error = %v, want ErrDeltaMismatch", err)
	}
}

func TestApplyDeltaIsAtomicOnCorruptInput(t *testing.T) {
	delta := fixture(t, "delta-1-2.bin")
	engine := loadSnapshot(t, "snapshot-1.bin", nil)
	want := dumpEngine(engine)
	for cut := 0; cut < len(delta); cut += max(1, len(delta)/200) {
		err := engine.ApplyDelta(bytes.NewReader(delta[:cut]))
		if err == nil {
			t.Fatalf("ApplyDelta(truncated at %d) succeeded", cut)
		}
		if !errors.Is(err, io.ErrUnexpectedEOF) && !errors.Is(err, read.ErrCorrupt) {
			t.Fatalf("ApplyDelta(truncated at %d) error = %v, want a truncation error", cut, err)
		}
		if got := dumpEngine(engine); got != want {
			t.Fatalf("failed delta (truncated at %d) modified the engine", cut)
		}
	}
}

func TestDeltasKeepFilteredTypesAndFieldsFiltered(t *testing.T) {
	// As in Java, a field rule only narrows a type the rules do not include
	// as a whole.
	filter := read.NewTypeFilter().ExcludeAll().IncludeField("MovieRecord", "id").Build()
	engine := loadSnapshot(t, "snapshot-1.bin", &filter)
	if err := engine.ApplyDelta(bytes.NewReader(fixture(t, "delta-1-2.bin"))); err != nil {
		t.Fatalf("ApplyDelta() on a filtered state error = %v", err)
	}
	want := loadSnapshot(t, "snapshot-2.bin", &filter)
	if got, want := dumpEngine(engine), dumpEngine(want); got != want {
		t.Fatalf("filtered state after delta:\n%s\nwant:\n%s", got, want)
	}
	if _, ok := engine.Type("CollectionRecord"); ok {
		t.Fatalf("excluded type appeared after delta")
	}
	movie, _ := engine.Type("MovieRecord")
	if movie.Object.FieldIndex("rating") >= 0 {
		t.Fatalf("excluded field appeared after delta")
	}
	if got, want := checksum.ForEngine(engine), checksum.ForEngine(want); got != want {
		t.Fatalf("checksum of filtered state = %d, want %d", got, want)
	}
}

func TestReadSnapshotRejectsTruncatedInput(t *testing.T) {
	snapshot := fixture(t, "snapshot-1.bin")
	for cut := 0; cut < len(snapshot); cut++ {
		if _, err := read.ReadSnapshot(bytes.NewReader(snapshot[:cut])); err == nil {
			t.Fatalf("ReadSnapshot(truncated at %d of %d) succeeded", cut, len(snapshot))
		}
	}
}

// Corrupting any byte must give an error or a state that reads without
// panicking; it must never panic.
func TestCorruptBlobsDoNotPanic(t *testing.T) {
	snapshot, delta := fixture(t, "snapshot-1.bin"), fixture(t, "delta-1-2.bin")
	for _, flip := range []byte{0x01, 0x80, 0xff} {
		for i := range snapshot {
			data := bytes.Clone(snapshot)
			data[i] ^= flip
			exercise(t, data, delta)
		}
		for i := range delta {
			data := bytes.Clone(delta)
			data[i] ^= flip
			exercise(t, snapshot, data)
		}
	}
}

// exercise loads a snapshot, applies a delta and reads everything.
func exercise(t testing.TB, snapshot, delta []byte) {
	engine, err := read.ReadSnapshot(bytes.NewReader(snapshot))
	if err != nil {
		return
	}
	dumpEngine(engine)
	checksum.ForEngine(engine)
	if err := engine.ApplyDelta(bytes.NewReader(delta)); err != nil {
		return
	}
	dumpEngine(engine)
	checksum.ForEngine(engine)
}

func FuzzReadSnapshot(f *testing.F) {
	f.Add(fixture(f, "snapshot-1.bin"))
	f.Add(fixture(f, "snapshot-2.bin"))
	f.Fuzz(func(t *testing.T, data []byte) {
		exercise(t, data, nil)
	})
}

func FuzzApplyDelta(f *testing.F) {
	snapshot := fixture(f, "snapshot-1.bin")
	f.Add(fixture(f, "delta-1-2.bin"))
	f.Fuzz(func(t *testing.T, delta []byte) {
		exercise(t, snapshot, delta)
	})
}
