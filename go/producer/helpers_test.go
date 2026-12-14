// SPDX-License-Identifier: Apache-2.0

package producer

import (
	"bytes"
	"context"
	"fmt"
	"slices"
	"sort"
	"strings"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

func must(s schema.Schema, err error) schema.Schema {
	if err != nil {
		panic(err)
	}
	return s
}

var (
	movieSchema = must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "title", Type: schema.Reference, ReferencedType: "String"},
	}, "id"))
	stringSchema = must(schema.Object("String", []schema.Field{{Name: "value", Type: schema.String}}))
)

// counter returns a minter of 1, 2, 3, ...
func counter() VersionMinter {
	var v int64
	return VersionMinterFunc(func() int64 { v++; return v })
}

// newTestProducer returns a producer of Movie and String with versions 1,
// 2, 3, ... staging in memory.
func newTestProducer(t *testing.T, publisher Publisher, opts ...Option) *Producer {
	t.Helper()
	opts = append([]Option{WithVersionMinter(counter()), WithBlobStager(NewInMemoryBlobStager())}, opts...)
	p, err := New(publisher, opts...)
	if err != nil {
		t.Fatalf("New() error = %v", err)
	}
	if err := p.InitializeDataModel(movieSchema, stringSchema); err != nil {
		t.Fatalf("InitializeDataModel() error = %v", err)
	}
	return p
}

// movies adds one Movie per title, with ids 1, 2, ...
func movies(titles ...string) func(*WriteState) error {
	return func(state *WriteState) error {
		e := state.Engine()
		for i, title := range titles {
			ref, err := e.AddString(title)
			if err != nil {
				return err
			}
			if _, err := e.Add("Movie", write.Record{"id": int64(i + 1), "title": write.Ref(ref)}); err != nil {
				return err
			}
		}
		return nil
	}
}

func mustCycle(t *testing.T, p *Producer, populate func(*WriteState) error) int64 {
	t.Helper()
	v, err := p.RunCycle(context.Background(), populate)
	if err != nil {
		t.Fatalf("RunCycle() error = %v", err)
	}
	return v
}

func readSnapshot(t *testing.T, data []byte) *read.Engine {
	t.Helper()
	e, err := read.ReadSnapshot(bytes.NewReader(data))
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	return &e
}

func snapshotOf(t *testing.T, pub *InMemoryPublisher, version int64) *read.Engine {
	t.Helper()
	data, ok := pub.Snapshot(version)
	if !ok {
		t.Fatalf("snapshot %d not published; have %v", version, pub.Names())
	}
	return readSnapshot(t, data)
}

func applyDelta(t *testing.T, e *read.Engine, data []byte, ok bool, what string) {
	t.Helper()
	if !ok {
		t.Fatalf("%s not published", what)
	}
	if err := e.ApplyDelta(bytes.NewReader(data)); err != nil {
		t.Fatalf("apply %s: %v", what, err)
	}
}

// logical renders every populated record of every type, references
// inlined, sorted: a view of a state independent of ordinals.
func logical(e *read.Engine) string {
	return logicalOf(e, func(string) bool { return true })
}

// logicalOf is logical over the types keep selects.
func logicalOf(e *read.Engine, keep func(typeName string) bool) string {
	var lines []string
	for _, t := range e.Types {
		if !keep(t.Schema.Name) {
			continue
		}
		var recs []string
		for o := range ordinals(t) {
			recs = append(recs, render(e, t.Schema.Name, o))
		}
		if len(recs) == 0 {
			continue // a delta leaves out types without records
		}
		sort.Strings(recs)
		lines = append(lines, t.Schema.Name+": "+strings.Join(recs, " "))
	}
	sort.Strings(lines)
	return strings.Join(lines, "\n")
}

func ordinals(t read.TypeState) func(func(int32) bool) {
	switch {
	case t.Object != nil:
		return t.Object.Ordinals()
	case t.List != nil:
		return t.List.Ordinals()
	case t.Set != nil:
		return t.Set.Ordinals()
	default:
		return t.Map.Ordinals()
	}
}

func render(e *read.Engine, typeName string, o int32) string {
	t, _ := e.Type(typeName)
	switch {
	case t.Object != nil:
		var parts []string
		for i, f := range t.Schema.Fields {
			if t.Object.IsNull(o, i) {
				parts = append(parts, "~")
				continue
			}
			switch f.Type {
			case schema.Reference:
				r, _ := t.Object.ReadOrdinalByIndex(o, i)
				parts = append(parts, render(e, f.ReferencedType, r))
			case schema.Int:
				v, _ := t.Object.ReadIntByIndex(o, i)
				parts = append(parts, fmt.Sprint(v))
			case schema.Long:
				v, _ := t.Object.ReadLongByIndex(o, i)
				parts = append(parts, fmt.Sprint(v))
			case schema.String:
				v, _ := t.Object.ReadStringByIndex(o, i)
				parts = append(parts, fmt.Sprintf("%q", v))
			case schema.Boolean:
				v, _ := t.Object.ReadBoolByIndex(o, i)
				parts = append(parts, fmt.Sprint(v))
			case schema.Float:
				v, _ := t.Object.ReadFloatByIndex(o, i)
				parts = append(parts, fmt.Sprint(v))
			case schema.Double:
				v, _ := t.Object.ReadDoubleByIndex(o, i)
				parts = append(parts, fmt.Sprint(v))
			case schema.Bytes:
				v, _ := t.Object.ReadBytesByIndex(o, i)
				parts = append(parts, fmt.Sprintf("%x", v))
			}
		}
		return "(" + strings.Join(parts, ",") + ")"
	case t.List != nil:
		var parts []string
		for _, el := range t.List.Elements(o) {
			parts = append(parts, render(e, t.Schema.Element, el))
		}
		return "[" + strings.Join(parts, ",") + "]"
	case t.Set != nil:
		var parts []string
		for _, el := range t.Set.Elements(o) {
			parts = append(parts, render(e, t.Schema.Element, el))
		}
		slices.Sort(parts)
		return "{" + strings.Join(parts, ",") + "}"
	default:
		var parts []string
		for _, en := range t.Map.Entries(o) {
			parts = append(parts, render(e, t.Schema.Key, en.KeyOrdinal)+"="+render(e, t.Schema.Value, en.ValueOrdinal))
		}
		slices.Sort(parts)
		return "{" + strings.Join(parts, ",") + "}"
	}
}

func commonChecksum(t *testing.T, state, other *read.Engine) int32 {
	t.Helper()
	common, err := commonTypes(state, other)
	if err != nil {
		t.Fatal(err)
	}
	return typesChecksum(state, common, 1)
}

// requireChain checks Hollow's integrity invariant over a published chain:
// the snapshot of the first version, with each delta applied, has the
// checksum and the records of each version's snapshot; and the reverse
// deltas lead back.
func requireChain(t *testing.T, pub *InMemoryPublisher, versions ...int64) {
	t.Helper()
	state := snapshotOf(t, pub, versions[0])
	for i := 1; i < len(versions); i++ {
		from, to := versions[i-1], versions[i]
		data, ok := pub.Delta(from, to)
		applyDelta(t, state, data, ok, fmt.Sprintf("delta %d-%d", from, to))
		if want, ok := pub.Snapshot(to); ok {
			snap := readSnapshot(t, want)
			if got, want := commonChecksum(t, state, snap), commonChecksum(t, snap, state); got != want {
				t.Fatalf("version %d: delta-applied checksum %d, snapshot checksum %d", to, got, want)
			}
			// A delta cannot add a type to a state (as in Java), so compare
			// the types the delta-applied state has.
			inState := func(name string) bool { _, ok := state.Type(name); return ok }
			if got, want := logical(state), logicalOf(snap, inState); got != want {
				t.Fatalf("version %d: delta-applied state\n%s\nsnapshot\n%s", to, got, want)
			}
		}
	}
	for i := len(versions) - 1; i > 0; i-- {
		from, to := versions[i], versions[i-1]
		data, ok := pub.ReverseDelta(from, to)
		applyDelta(t, state, data, ok, fmt.Sprintf("reverse delta %d-%d", from, to))
		if want, ok := pub.Snapshot(to); ok {
			snap := readSnapshot(t, want)
			if got, want := commonChecksum(t, state, snap), commonChecksum(t, snap, state); got != want {
				t.Fatalf("version %d: reverse-delta checksum %d, snapshot checksum %d", to, got, want)
			}
		}
	}
}

// recorder records listener events.
type recorder struct {
	events []string
}

func (r *recorder) add(format string, args ...any) {
	r.events = append(r.events, fmt.Sprintf(format, args...))
}

func (r *recorder) OnNewDeltaChain(v int64) { r.add("newDeltaChain %d", v) }
func (r *recorder) OnCycleStart(v int64)    { r.add("cycleStart %d", v) }
func (r *recorder) OnCycleComplete(s Status) {
	r.add("cycleComplete %d ok=%t", s.Version, s.Succeeded())
}
func (r *recorder) OnPopulateStart(v int64) { r.add("populateStart %d", v) }
func (r *recorder) OnPopulateComplete(s Status) {
	r.add("populateComplete %d ok=%t", s.Version, s.Succeeded())
}
func (r *recorder) OnNoDeltaAvailable(v int64) { r.add("noDelta %d", v) }
func (r *recorder) OnPublishStart(v int64)     { r.add("publishStart %d", v) }
func (r *recorder) OnBlobStage(s BlobStatus) {
	r.add("stage %s ok=%t", BlobName(s.Blob), s.Err == nil)
}
func (r *recorder) OnBlobPublish(s BlobStatus) {
	r.add("publish %s ok=%t", BlobName(s.Blob), s.Err == nil)
}
func (r *recorder) OnPublishComplete(s Status) {
	r.add("publishComplete %d ok=%t", s.Version, s.Succeeded())
}
func (r *recorder) OnIntegrityCheckStart(v int64) { r.add("integrityStart %d", v) }
func (r *recorder) OnIntegrityCheckComplete(s Status) {
	r.add("integrityComplete %d ok=%t", s.Version, s.Succeeded())
}
func (r *recorder) OnValidationStatusStart(v int64) { r.add("validationStart %d", v) }
func (r *recorder) OnValidationStatusComplete(s ValidationStatus) {
	r.add("validationComplete %d passed=%t", s.Version, s.Passed())
}
func (r *recorder) OnAnnouncementStart(v int64) { r.add("announceStart %d", v) }
func (r *recorder) OnAnnouncementComplete(s Status) {
	r.add("announceComplete %d ok=%t", s.Version, s.Succeeded())
}
func (r *recorder) OnIncrementalPopulateStart(v int64) { r.add("incrementalStart %d", v) }
func (r *recorder) OnIncrementalPopulateComplete(s IncrementalPopulateStatus) {
	r.add("incrementalComplete %d removed=%d addedOrModified=%d", s.Version, s.Removed, s.AddedOrModified)
}
func (r *recorder) OnProducerRestoreStart(v int64) { r.add("restoreStart %d", v) }
func (r *recorder) OnProducerRestoreComplete(s RestoreStatus) {
	r.add("restoreComplete %d ok=%t", s.ReachedVersion, s.Err == nil)
}

// schemaObject returns an object type with a long primary key id.
func schemaObject(name string) (schema.Schema, error) {
	return schema.Object(name, []schema.Field{{Name: "id", Type: schema.Long}}, "id")
}
