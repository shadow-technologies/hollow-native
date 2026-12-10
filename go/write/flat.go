// SPDX-License-Identifier: Apache-2.0

package write

import (
	"errors"
	"fmt"
	"maps"

	"github.com/shadow-technologies/hollow-native/go/schema"
)

// SchemaSource looks up the schema of a type. An *Engine is one.
type SchemaSource interface {
	// Schema returns the schema of the named type, and false if there is
	// no such type.
	Schema(typeName string) (schema.Schema, bool)
}

// FlatRecord is a self-contained record: a top-level record together with
// every record it references, ready to be added to any write engine with
// the same data model (Java's FlatRecord). An incremental producer carries
// each added or modified record as one.
//
// A FlatRecord is immutable and safe to share.
type FlatRecord struct {
	entries []flatEntry // referenced records before their referencers; the last is the top-level record
	data    []byte
	schemas map[string]schema.Schema
}

type flatEntry struct {
	typeName   string
	start, end int
}

// Type returns the type of the top-level record.
func (f *FlatRecord) Type() string {
	return f.entries[len(f.entries)-1].typeName
}

// NumRecords returns the number of records the flat record holds, the
// top-level record included.
func (f *FlatRecord) NumRecords() int {
	return len(f.entries)
}

// Schemas returns the schemas of the record's types.
func (f *FlatRecord) Schemas() map[string]schema.Schema {
	return maps.Clone(f.schemas)
}

func (f *FlatRecord) record(i int) []byte {
	en := f.entries[i]
	return f.data[en.start:en.end]
}

// FlatRecordWriter builds a FlatRecord (Java's FlatRecordWriter). Add the
// referenced records first, each add returning the ordinal by which later
// records of the same flat record refer to it, and the top-level record
// last; then Generate the flat record, and Reset the writer to build the
// next one. Its methods mirror Engine's, so code that populates an engine
// can populate a flat record.
//
// A FlatRecordWriter is not safe for concurrent use.
type FlatRecordWriter struct {
	schemas SchemaSource
	layouts map[string]*objectLayout
	used    map[string]schema.Schema
	entries []flatEntry
	data    []byte
	refs    []Ref
	pairs   []MapEntry
}

// NewFlatRecordWriter returns a writer of flat records whose types are
// looked up in schemas, normally the engine the records are meant for.
func NewFlatRecordWriter(schemas SchemaSource) *FlatRecordWriter {
	return &FlatRecordWriter{schemas: schemas, layouts: map[string]*objectLayout{}, used: map[string]schema.Schema{}}
}

// Reset discards the records added since the last Reset.
func (w *FlatRecordWriter) Reset() {
	w.entries = w.entries[:0]
	w.data = w.data[:0]
	clear(w.used)
}

// NewObjectRecord returns an empty record of an object type.
func (w *FlatRecordWriter) NewObjectRecord(typeName string) (*ObjectRecord, error) {
	l, err := w.layout(typeName)
	if err != nil {
		return nil, err
	}
	return newObjectRecord(l), nil
}

func (w *FlatRecordWriter) layout(typeName string) (*objectLayout, error) {
	if l, ok := w.layouts[typeName]; ok {
		return l, nil
	}
	s, err := w.schema(typeName, schema.ObjectKind)
	if err != nil {
		return nil, err
	}
	l := newObjectLayout(s)
	w.layouts[typeName] = l
	return l, nil
}

func (w *FlatRecordWriter) schema(typeName string, kind schema.Kind) (schema.Schema, error) {
	s, ok := w.schemas.Schema(typeName)
	if !ok {
		return schema.Schema{}, fmt.Errorf("type %s is not registered", typeName)
	}
	if s.Kind != kind {
		return schema.Schema{}, fmt.Errorf("type %s is a %v, not a %v", typeName, s.Kind, kind)
	}
	return s, nil
}

// AddObject adds an object record and returns its ordinal within the flat
// record. Its reference fields must hold ordinals of records added before,
// of the referenced type.
func (w *FlatRecordWriter) AddObject(r *ObjectRecord) (int32, error) {
	if r.err != nil {
		return -1, r.err
	}
	s := r.layout.schema
	if registered, ok := w.schemas.Schema(s.Name); ok && !schemasEqual(registered, s) {
		return -1, fmt.Errorf("record schema for %s differs from the registered schema", s.Name)
	}
	rec := r.serialize()
	pos := 0
	for i, t := range r.layout.types {
		if t == schema.Reference && rec[pos] != nullByte {
			ordinal, _ := readVarInt(rec, pos)
			if err := w.checkRef(s.Fields[i].ReferencedType, ordinal); err != nil {
				return -1, fmt.Errorf("field %s.%s: %w", s.Name, s.Fields[i].Name, err)
			}
		}
		pos = skipField(rec, pos, t)
	}
	return w.append(s, rec), nil
}

// AddList adds a list record of elements added before, in order.
func (w *FlatRecordWriter) AddList(typeName string, elements []Ref) (int32, error) {
	s, err := w.schema(typeName, schema.ListKind)
	if err != nil {
		return -1, err
	}
	for _, el := range elements {
		if err := w.checkRef(s.Element, int32(el)); err != nil {
			return -1, fmt.Errorf("list %s: %w", typeName, err)
		}
	}
	start := len(w.data)
	w.data = appendVarInt(w.data, int32(len(elements)))
	for _, el := range elements {
		w.data = appendVarInt(w.data, int32(el))
	}
	return w.appendAt(s, start), nil
}

// AddSet adds a set record of elements added before.
func (w *FlatRecordWriter) AddSet(typeName string, elements []Ref) (int32, error) {
	s, err := w.schema(typeName, schema.SetKind)
	if err != nil {
		return -1, err
	}
	for _, el := range elements {
		if err := w.checkRef(s.Element, int32(el)); err != nil {
			return -1, fmt.Errorf("set %s: %w", typeName, err)
		}
	}
	w.refs = append(w.refs[:0], elements...)
	start := len(w.data)
	w.data = appendSetRecord(w.data, w.refs)
	return w.appendAt(s, start), nil
}

// AddMap adds a map record whose keys and values were added before.
func (w *FlatRecordWriter) AddMap(typeName string, entries []MapEntry) (int32, error) {
	s, err := w.schema(typeName, schema.MapKind)
	if err != nil {
		return -1, err
	}
	for _, en := range entries {
		if err := w.checkRef(s.Key, int32(en.Key)); err != nil {
			return -1, fmt.Errorf("map %s key: %w", typeName, err)
		}
		if err := w.checkRef(s.Value, int32(en.Value)); err != nil {
			return -1, fmt.Errorf("map %s value: %w", typeName, err)
		}
	}
	w.pairs = append(w.pairs[:0], entries...)
	start := len(w.data)
	w.data = appendMapRecord(w.data, w.pairs)
	return w.appendAt(s, start), nil
}

func (w *FlatRecordWriter) checkRef(typeName string, ordinal int32) error {
	if ordinal < 0 || int(ordinal) >= len(w.entries) {
		return fmt.Errorf("ordinal %d does not name a record added before", ordinal)
	}
	if got := w.entries[ordinal].typeName; got != typeName {
		return fmt.Errorf("ordinal %d is a %s record, not a %s", ordinal, got, typeName)
	}
	return nil
}

func (w *FlatRecordWriter) append(s schema.Schema, rec []byte) int32 {
	start := len(w.data)
	w.data = append(w.data, rec...)
	return w.appendAt(s, start)
}

func (w *FlatRecordWriter) appendAt(s schema.Schema, start int) int32 {
	w.used[s.Name] = s
	w.entries = append(w.entries, flatEntry{typeName: s.Name, start: start, end: len(w.data)})
	return int32(len(w.entries) - 1)
}

// errEmptyFlatRecord is returned when generating a flat record of nothing.
var errEmptyFlatRecord = errors.New("flat record has no records")

// Generate returns the flat record of the records added since the last
// Reset; the last one added is the top-level record. The writer keeps its
// records until Reset.
func (w *FlatRecordWriter) Generate() (*FlatRecord, error) {
	if len(w.entries) == 0 {
		return nil, errEmptyFlatRecord
	}
	return &FlatRecord{
		entries: append([]flatEntry(nil), w.entries...),
		data:    append([]byte(nil), w.data...),
		schemas: maps.Clone(w.used),
	}, nil
}

// AddFlatRecord adds every record of a flat record, the referenced ones
// first, and returns the ordinal of its top-level record
// (FlatRecordDumper.dump). Types the engine does not have are registered
// from the flat record's schemas.
func (e *Engine) AddFlatRecord(f *FlatRecord) (int32, error) {
	if f == nil || len(f.entries) == 0 {
		return -1, errEmptyFlatRecord
	}
	// Every record is added in the phase the first one is, so that a flat
	// record is never split over two cycles.
	phase := e.phase.Load()
	if err := e.registerFlatTypes(f); err != nil {
		return -1, err
	}
	s := scratchPool.Get().(*collectionScratch)
	defer scratchPool.Put(s)
	ordinals := make([]int32, len(f.entries))
	lookup := func(_ int, local int32) int32 { return ordinals[local] }
	for i, en := range f.entries {
		ts, err := e.acceptingType(en.typeName)
		if err != nil {
			return -1, err
		}
		s.buf, _ = ts.remapRecord(s.buf[:0], f.record(i), lookup)
		if ordinals[i], err = ts.addIn(s.buf, phase); err != nil {
			return -1, err
		}
	}
	return ordinals[len(ordinals)-1], nil
}

// registerFlatTypes registers the flat record's types the engine lacks, and
// checks the others have the same schema.
func (e *Engine) registerFlatTypes(f *FlatRecord) error {
	for name, s := range f.schemas {
		registered, ok := e.Schema(name)
		if !ok {
			if err := e.AddType(s); err != nil {
				return err
			}
			continue
		}
		if !schemasEqual(registered, s) {
			return fmt.Errorf("flat record type %s has a different schema than the engine's", name)
		}
	}
	return nil
}
