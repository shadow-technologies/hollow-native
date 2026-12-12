// SPDX-License-Identifier: Apache-2.0

package write

import (
	"errors"
	"fmt"
	"strings"
	"sync"

	"github.com/shadow-technologies/hollow-native/go/internal/keypath"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// RecordKey identifies an object record by its type and the values of its
// primary key fields, in the order of the schema's primary key (Java's
// RecordPrimaryKey). Values take the Go types Record documents for each
// field type.
type RecordKey struct {
	// Type is the name of the record's object type.
	Type string
	// Key holds the values of the primary key fields, in key order.
	Key []any
}

// Mutations collects the changes an incremental cycle makes to the previous
// state, keyed by type and primary key (the event map of Java's
// HollowProducer.Incremental). A later change to a key replaces an earlier
// one, except AddIfAbsent, which never replaces a change already made.
//
// Mutations are safe for concurrent use. Apply them with
// Engine.ApplyMutations.
type Mutations struct {
	engine *Engine

	mu       sync.Mutex
	index    map[string]int // type and canonical key -> position in list
	list     []mutation
	encoders map[string]*keyEncoder
}

type mutationKind uint8

const (
	addOrModify mutationKind = iota
	addIfAbsent
	deleteRecord
)

type mutation struct {
	typeName string
	key      string
	kind     mutationKind
	record   *FlatRecord
}

// NewMutations returns an empty set of changes to the engine's previous
// state.
func (e *Engine) NewMutations() *Mutations {
	return &Mutations{engine: e, index: map[string]int{}, encoders: map[string]*keyEncoder{}}
}

// AddOrModify adds a record, replacing the record of the previous state
// with the same primary key (and whatever it alone referenced).
//
// It returns an error when a primary key path of the record's type ends at
// a reference (a trailing "!"): a record cannot be keyed by the ordinal it
// references, as in Java. Delete, given the referenced ordinal, can.
func (m *Mutations) AddOrModify(r *FlatRecord) error {
	return m.putRecord(r, addOrModify)
}

// AddIfAbsent adds a record unless the previous state holds one with the
// same primary key, or a change for that key was already made. A key path
// that ends at a reference is refused, as by AddOrModify.
func (m *Mutations) AddIfAbsent(r *FlatRecord) error {
	return m.putRecord(r, addIfAbsent)
}

// Delete removes the record with the given primary key (and whatever it
// alone referenced). Deleting a key the previous state does not hold does
// nothing. A key path that ends at a reference (a trailing "!") takes the
// referenced record's ordinal in the previous state, as a Ref.
func (m *Mutations) Delete(key RecordKey) error {
	enc, err := m.encoder(key.Type)
	if err != nil {
		return err
	}
	k, err := enc.encodeValues(nil, key.Key)
	if err != nil {
		return err
	}
	m.put(mutation{typeName: key.Type, key: string(k), kind: deleteRecord})
	return nil
}

// DeleteRecord removes the record with the same primary key as r. A key
// path that ends at a reference is refused, as by AddOrModify.
func (m *Mutations) DeleteRecord(r *FlatRecord) error {
	k, err := m.flatKey(r)
	if err != nil {
		return err
	}
	m.put(mutation{typeName: r.Type(), key: k, kind: deleteRecord})
	return nil
}

// Len returns the number of keys changed.
func (m *Mutations) Len() int {
	m.mu.Lock()
	defer m.mu.Unlock()
	return len(m.list)
}

// Counts returns how many keys are deleted and how many added or modified.
func (m *Mutations) Counts() (removed, addedOrModified int) {
	m.mu.Lock()
	defer m.mu.Unlock()
	for _, mu := range m.list {
		if mu.kind == deleteRecord {
			removed++
		} else {
			addedOrModified++
		}
	}
	return removed, addedOrModified
}

func (m *Mutations) putRecord(r *FlatRecord, kind mutationKind) error {
	if r == nil || len(r.entries) == 0 {
		return errEmptyFlatRecord
	}
	// Types first seen in this record are registered now, so its key can
	// be resolved.
	if err := m.engine.registerFlatTypes(r); err != nil {
		return err
	}
	k, err := m.flatKey(r)
	if err != nil {
		return err
	}
	m.put(mutation{typeName: r.Type(), key: k, kind: kind, record: r})
	return nil
}

func (m *Mutations) put(mu mutation) {
	id := mu.typeName + "\x00" + mu.key
	m.mu.Lock()
	defer m.mu.Unlock()
	if i, ok := m.index[id]; ok {
		if mu.kind != addIfAbsent {
			m.list[i] = mu
		}
		return
	}
	m.index[id] = len(m.list)
	m.list = append(m.list, mu)
}

func (m *Mutations) flatKey(r *FlatRecord) (string, error) {
	enc, err := m.encoder(r.Type())
	if err != nil {
		return "", err
	}
	if enc.referencePath != "" {
		// A flat record's references are positions in the flat record, the
		// previous state's are ordinals: the keys could never be compared.
		// Java refuses such a key too ("Cannot extract POJO primary key from
		// a REFERENCE mapped field type").
		return "", fmt.Errorf("type %s: primary key path %s ends at a reference, which cannot key a record to add or delete: "+
			"key the type by fields of the referenced type (%s.<field>), or delete by the referenced ordinal with Delete",
			enc.typeName, enc.referencePath, strings.TrimSuffix(enc.referencePath, "!"))
	}
	k, err := enc.appendFromFlat(nil, r)
	return string(k), err
}

func (m *Mutations) encoder(typeName string) (*keyEncoder, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if enc, ok := m.encoders[typeName]; ok {
		return enc, nil
	}
	enc, err := m.engine.newKeyEncoder(typeName)
	if err != nil {
		return nil, err
	}
	m.encoders[typeName] = enc
	return enc, nil
}

// ApplyMutations populates the cycle incrementally
// (HollowIncrementalCyclePopulator): every record of the previous state is
// carried over; the records whose keys the mutations name are removed
// together with everything they reference that no other record references;
// then the added and modified records are added.
//
// Call it at the start of a cycle, instead of adding the complete state.
// Records are added in the order their keys were first changed, so the
// result does not depend on scheduling.
func (e *Engine) ApplyMutations(m *Mutations) error {
	return e.ApplyMutationsWithPriorState(m, nil)
}

// ApplyMutationsWithPriorState is ApplyMutations finding what the removed
// records alone referenced in prior, the read state of the previous cycle
// (HollowProducer.WriteState.getPriorState), as Java's
// HollowIncrementalCyclePopulator does. prior must hold the engine's
// previous state, ordinals included: the state the last cycle published,
// or the one the engine was restored from.
//
// The two differ only when the data model changed since prior was
// produced, typically in the first cycle after restoring a state written
// with an older model: records reachable only through fields or types the
// engine no longer has are then found, and removed, through prior. With a
// nil prior, or one whose data model is the engine's, the engine's own
// previous records are traversed.
func (e *Engine) ApplyMutationsWithPriorState(m *Mutations, prior *read.Engine) error {
	if m == nil || m.engine != e {
		return errors.New("mutations belong to another engine")
	}
	if err := e.AddAllObjectsFromPreviousCycle(); err != nil {
		return err
	}
	m.mu.Lock()
	list := append([]mutation(nil), m.list...)
	encoders := make(map[string]*keyEncoder, len(m.encoders))
	for name, enc := range m.encoders {
		encoders[name] = enc
	}
	m.mu.Unlock()

	byType := map[string]map[string]int{}
	for i, mu := range list {
		keys := byType[mu.typeName]
		if keys == nil {
			keys = map[string]int{}
			byType[mu.typeName] = keys
		}
		keys[mu.key] = i
	}
	found := make([]bool, len(list))
	remove := ordinalSets{}
	for typeName, keys := range byType {
		ts := e.typeState(typeName)
		if ts == nil {
			continue
		}
		enc := encoders[typeName]
		var buf []byte
		ts.previous.forEachOrdinal(func(ordinal int32) {
			buf = enc.appendFromEngine(buf[:0], ordinal)
			i, ok := keys[string(buf)]
			if !ok {
				return
			}
			if list[i].kind == addIfAbsent {
				found[i] = true
			} else {
				remove.get(ts).set(ordinal)
			}
		})
	}
	if len(remove) > 0 {
		if prior != nil && !e.hasDataModelOf(prior) {
			remove = e.closureInPriorState(remove, prior)
		} else {
			e.addTransitiveMatches(remove)
			e.removeReferencedOutsideClosure(remove)
		}
		for ts, set := range remove {
			set.forEachOrdinal(ts.current.clear)
		}
	}
	for i, mu := range list {
		if mu.kind == deleteRecord || (mu.kind == addIfAbsent && found[i]) {
			continue
		}
		if _, err := e.AddFlatRecord(mu.record); err != nil {
			return fmt.Errorf("add %s record: %w", mu.typeName, err)
		}
	}
	return nil
}

// hasDataModelOf reports whether the engine has every type of state, with
// the same schema.
func (e *Engine) hasDataModelOf(state *read.Engine) bool {
	for _, t := range state.Types {
		ts := e.typeState(t.Schema.Name)
		if ts == nil || ts.schema.String() != t.Schema.String() {
			return false
		}
	}
	return true
}

// closureInPriorState extends the records marked for removal with what they
// alone reference, traversing prior (see ApplyMutationsWithPriorState), and
// returns the result for the types the engine has.
func (e *Engine) closureInPriorState(remove ordinalSets, prior *read.Engine) ordinalSets {
	t := newReadTraversal(prior)
	sets := make([]*bitSet, len(t.types))
	for i, rt := range t.types {
		if ts := e.typeState(rt.Schema.Name); ts != nil {
			sets[i] = remove[ts]
		}
	}
	t.addTransitiveMatches(sets)
	t.removeReferencedOutsideClosure(sets)
	out := ordinalSets{}
	for i, rt := range t.types {
		if ts := e.typeState(rt.Schema.Name); ts != nil && sets[i] != nil {
			out[ts] = sets[i]
		}
	}
	// The records of a type prior lacks are removed all the same.
	for ts, set := range remove {
		if out[ts] == nil {
			out[ts] = set
		}
	}
	return out
}

// keyEncoder encodes the primary key of an object type canonically: per key
// field path, the length-prefixed serialized value of the field the path
// ends at (empty when the path crosses a null reference). Values given by
// the caller, records of the engine and records of a flat record encode
// alike, so keys compare as bytes.
type keyEncoder struct {
	typeName string
	paths    [][]keyStep
	// referencePath is the first key path that ends at a reference (a
	// trailing "!", or a referenced type whose own key does), if any: a
	// record cannot be keyed by it, only a key given as values.
	referencePath string
}

func (e *Engine) newKeyEncoder(typeName string) (*keyEncoder, error) {
	ts := e.typeState(typeName)
	if ts == nil {
		return nil, fmt.Errorf("type %s is not registered", typeName)
	}
	if ts.schema.Kind != schema.ObjectKind {
		return nil, fmt.Errorf("type %s is a %v; only object records have a primary key", typeName, ts.schema.Kind)
	}
	if len(ts.schema.PrimaryKey) == 0 {
		return nil, fmt.Errorf("type %s does not have a primary key defined", typeName)
	}
	enc := &keyEncoder{typeName: typeName}
	e.mu.RLock()
	defer e.mu.RUnlock()
	for _, path := range ts.schema.PrimaryKey {
		steps, err := e.resolveKeyPath(typeName, path)
		if errors.Is(err, keypath.ErrNotBindable) {
			return nil, fmt.Errorf("primary key %s.%s names a type that is not registered", typeName, path)
		}
		if err != nil {
			return nil, err
		}
		if len(steps) == 0 {
			return nil, fmt.Errorf("primary key %s.%s names no field", typeName, path)
		}
		last := steps[len(steps)-1]
		if enc.referencePath == "" && last.ts.layout.types[last.field] == schema.Reference {
			enc.referencePath = path
		}
		enc.paths = append(enc.paths, steps)
	}
	return enc, nil
}

func (k *keyEncoder) encodeValues(dst []byte, values []any) ([]byte, error) {
	if len(values) != len(k.paths) {
		return nil, fmt.Errorf("type %s: primary key has %d fields, %d values given", k.typeName, len(k.paths), len(values))
	}
	for i, path := range k.paths {
		last := path[len(path)-1]
		t := last.ts.layout.types[last.field]
		field, err := serializeFieldValue(t, values[i])
		if err != nil {
			return nil, fmt.Errorf("type %s: primary key field %d: %w", k.typeName, i, err)
		}
		dst = appendVarUint(dst, uint64(len(field)))
		dst = append(dst, field...)
	}
	return dst, nil
}

// appendFromEngine appends the key of a record the engine holds.
func (k *keyEncoder) appendFromEngine(dst []byte, ordinal int32) []byte {
	for _, path := range k.paths {
		dst = appendKeyField(dst, path, func(step keyStep, o int32) []byte { return step.ts.ords.record(o) }, ordinal)
	}
	return dst
}

// appendFromFlat appends the key of a flat record's top-level record.
func (k *keyEncoder) appendFromFlat(dst []byte, f *FlatRecord) ([]byte, error) {
	top := int32(len(f.entries) - 1)
	if f.entries[top].typeName != k.typeName {
		return nil, fmt.Errorf("flat record is a %s, not a %s", f.entries[top].typeName, k.typeName)
	}
	var err error
	for _, path := range k.paths {
		dst = appendKeyField(dst, path, func(step keyStep, o int32) []byte {
			if o < 0 || int(o) >= len(f.entries) || f.entries[o].typeName != step.ts.schema.Name {
				err = fmt.Errorf("flat record: primary key path reaches a record that is not a %s", step.ts.schema.Name)
				return nil
			}
			return f.record(int(o))
		}, top)
	}
	return dst, err
}

// appendKeyField follows a key path from a record and appends the
// length-prefixed serialized value it ends at.
func appendKeyField(dst []byte, path []keyStep, record func(keyStep, int32) []byte, ordinal int32) []byte {
	for i, step := range path {
		rec := record(step, ordinal)
		if rec == nil {
			break
		}
		pos := 0
		for _, t := range step.ts.layout.types[:step.field] {
			pos = skipField(rec, pos, t)
		}
		t := step.ts.layout.types[step.field]
		if i < len(path)-1 {
			if rec[pos] == nullByte {
				break
			}
			ordinal, _ = readVarInt(rec, pos)
			continue
		}
		field := rec[pos:skipField(rec, pos, t)]
		dst = appendVarUint(dst, uint64(len(field)))
		return append(dst, field...)
	}
	return appendVarUint(dst, 0)
}

// serializeFieldValue returns a value serialized as a field of type t is
// in a record (see Record for the Go types each field type takes).
func serializeFieldValue(t schema.FieldType, v any) ([]byte, error) {
	l := &objectLayout{schema: schema.Schema{Name: "key"}, types: []schema.FieldType{t}}
	r := newObjectRecord(l)
	if v != nil {
		if err := r.setAny(0, v); err != nil {
			return nil, err
		}
	}
	return r.serialize(), nil
}
