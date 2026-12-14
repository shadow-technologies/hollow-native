// SPDX-License-Identifier: Apache-2.0

package write

import (
	"bytes"
	"cmp"
	"encoding/binary"
	"errors"
	"fmt"
	"maps"
	"math"
	"math/bits"
	"slices"
	"strings"
	"sync"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// ErrFilteredState is returned when an engine is restored from a read state
// that was read with a type filter. Such a state lacks records the
// published state holds, so the delta of the next cycle would add the
// records of a left-out type again at ordinals consumers already use, and
// leave their old records in place.
var ErrFilteredState = errors.New("restore needs the whole published state: the read state was read with a type filter")

// ErrIncompatibleSchema is returned when an engine is restored from a read
// state in which a field of an object type has the same name as in the
// engine's schema and another type: the field's values cannot be carried
// over. Java refuses such a restore too (IncompatibleSchemaException). Give
// the changed field a new name instead.
var ErrIncompatibleSchema = errors.New("restore: a field has another type in the read state")

// RestoreFromRead returns an engine holding the state of a read engine as
// its previous state, with every type the read state has, so that the next
// cycle continues its delta chain.
func RestoreFromRead(state read.Engine) (*Engine, error) {
	e := New()
	for _, t := range state.Types {
		var err error
		if t.NumShards > 0 {
			err = e.AddTypeWithShards(t.Schema, t.NumShards)
		} else {
			err = e.AddType(t.Schema)
		}
		if err != nil {
			return nil, fmt.Errorf("restore type %s: %w", t.Schema.Name, err)
		}
	}
	if err := e.RestoreFrom(state); err != nil {
		return nil, err
	}
	return e, nil
}

// RestoreFrom seeds an empty engine with a read state as its previous state
// (HollowWriteStateEngine.restoreFrom), so the next cycle produces a delta
// from it. Every record keeps its ordinal, holes included: a record added
// again in the next cycle gets the ordinal it had, records not added again
// are removed by the delta, and new records fill the holes first: largest
// first in that cycle, as Java hands out the holes of a restored state
// (after ResetToLastPrepareForNextCycle too), smallest first in later ones.
//
// Only registered types are restored; types of the read state the engine
// does not have are ignored. A registered object type whose schema differs
// from the read state's is restored field by field, by name: a field the
// read state holds with another type is refused, with
// [ErrIncompatibleSchema], as Java refuses it. When the
// engine's schema has fields the read state lacks, a record added in the
// next cycle that equals a restored record in the fields both have takes
// the restored record's ordinal, unless another record of the cycle took
// it (Java's reuseOrdinalFromRestoredState): the delta then leaves the
// record, and those referring to it, alone. A type with a fixed shard count
// must match the read state's.
//
// The read state must be the whole published state: one read with a type
// filter ([read.Engine.Filtered]) is refused with [ErrFilteredState].
func (e *Engine) RestoreFrom(state read.Engine) error {
	if e.isWriting() {
		return fmt.Errorf("restore requires an engine that has not written a blob")
	}
	if state.Filtered() {
		return ErrFilteredState
	}
	for _, t := range state.Types {
		ts := e.typeState(t.Schema.Name)
		if ts == nil {
			continue
		}
		if ts.current.length() != 0 || ts.previous.length() != 0 {
			return fmt.Errorf("restore type %s: the engine already holds records", t.Schema.Name)
		}
		if ts.numShards != 0 && t.NumShards != 0 && ts.numShards != t.NumShards {
			return fmt.Errorf("restore type %s: the read state has %d shards, the engine %d", t.Schema.Name, t.NumShards, ts.numShards)
		}
		if ts.schema.Kind != t.Schema.Kind {
			return fmt.Errorf("restore type %s: kind %v in the engine, %v in the read state", t.Schema.Name, ts.schema.Kind, t.Schema.Kind)
		}
		if t.Object != nil {
			for _, f := range t.Object.Schema.Fields {
				if i, ok := ts.layout.index[f.Name]; ok && !sameField(ts.schema.Fields[i], f) {
					return fmt.Errorf("restore type %s: field %s is %s in the engine and %s in the read state: %w",
						t.Schema.Name, f.Name, fieldTypeName(ts.schema.Fields[i]), fieldTypeName(f), ErrIncompatibleSchema)
				}
			}
		}
	}
	for _, t := range state.Types {
		ts := e.typeState(t.Schema.Name)
		if ts == nil {
			continue
		}
		if err := ts.restore(t); err != nil {
			return fmt.Errorf("restore type %s: %w", t.Schema.Name, err)
		}
	}
	e.previousTag = state.Header.DestRandomizedTag
	e.nextTag = e.mintTag()
	e.previousHeaderTags = maps.Clone(state.Header.HeaderTags)
	if e.previousHeaderTags == nil {
		e.previousHeaderTags = map[string]string{}
	}
	return nil
}

func (ts *typeState) restore(t read.TypeState) error {
	if ts.numShards == 0 && t.NumShards > 0 {
		ts.numShards, ts.resetNumShards = t.NumShards, t.NumShards
	}
	var err error
	switch {
	case t.Object != nil:
		err = ts.restoreObjects(t.Object)
	case t.List != nil:
		err = restoreRecords(ts, t.List.Populated, t.List.IsPopulated, func(ordinal int32, b []byte) []byte {
			elements := t.List.Elements(ordinal)
			b = appendVarInt(b, int32(len(elements)))
			for _, el := range elements {
				b = appendVarInt(b, el)
			}
			return b
		})
	case t.Set != nil:
		err = restoreRecords(ts, t.Set.Populated, t.Set.IsPopulated, func(ordinal int32, b []byte) []byte {
			elements := slices.Clone(t.Set.Elements(ordinal))
			slices.Sort(elements)
			b = appendVarInt(b, int32(len(elements)))
			previous := int32(0)
			for _, el := range elements {
				b = appendVarInt(b, el-previous)
				previous = el
			}
			return b
		})
	case t.Map != nil:
		err = restoreRecords(ts, t.Map.Populated, t.Map.IsPopulated, func(ordinal int32, b []byte) []byte {
			entries := slices.Clone(t.Map.Entries(ordinal))
			slices.SortFunc(entries, func(a, b read.MapEntry) int {
				if c := cmp.Compare(a.KeyOrdinal, b.KeyOrdinal); c != 0 {
					return c
				}
				return cmp.Compare(a.ValueOrdinal, b.ValueOrdinal)
			})
			b = appendVarInt(b, int32(len(entries)))
			previous := int32(0)
			for _, en := range entries {
				b = appendVarInt(b, en.KeyOrdinal-previous)
				b = appendVarInt(b, en.ValueOrdinal)
				previous = en.KeyOrdinal
			}
			return b
		})
	default:
		return nil
	}
	if err != nil {
		return err
	}
	ts.ords.reserve()
	ts.ords.freeLargestFirst()
	ts.freshRestore = true
	return nil
}

// restoreRecords stores the serialized record of every populated ordinal
// under that ordinal and marks it populated in the previous cycle.
func restoreRecords(ts *typeState, populated []uint64, isPopulated func(int32) bool, encode func(int32, []byte) []byte) error {
	var buf []byte
	for wi, w := range populated {
		for ; w != 0; w &= w - 1 {
			ordinal := int32(wi*64) + int32(bits.TrailingZeros64(w))
			if !isPopulated(ordinal) {
				continue
			}
			if ordinal > maxOrdinal {
				return fmt.Errorf("ordinal %d exceeds the maximum of %d", ordinal, maxOrdinal)
			}
			buf = encode(ordinal, buf[:0])
			ts.ords.put(ordinal, buf)
			ts.previous.set(ordinal)
		}
	}
	return nil
}

// restoreObjects copies object records field by field, by name: fields the
// read state lacks are null. RestoreFrom has refused a field the read state
// holds with another type.
func (ts *typeState) restoreObjects(state *read.ObjectState) error {
	fields := ts.layout.schema.Fields
	source := make([]int, len(fields))
	for i := range source {
		source[i] = -1
	}
	for j, f := range state.Schema.Fields {
		if i, ok := ts.layout.index[f.Name]; ok {
			source[i] = j
		}
	}
	var lacking []bool
	for i, j := range source {
		if j < 0 {
			if lacking == nil {
				lacking = make([]bool, len(fields))
			}
			lacking[i] = true
		}
	}
	if lacking != nil && state.PopulatedCount() > 0 {
		ts.restored = &restoredObjects{lacking: lacking}
	}
	r := newObjectRecord(ts.layout)
	return restoreRecords(ts, state.Populated, state.IsPopulated, func(ordinal int32, b []byte) []byte {
		r.Reset()
		for i, f := range fields {
			j := source[i]
			if j < 0 {
				continue
			}
			switch f.Type {
			case schema.Int:
				if v, ok := state.ReadIntByIndex(ordinal, j); ok {
					r.setInt(i, v)
				}
			case schema.Long:
				if v, ok := state.ReadLongByIndex(ordinal, j); ok {
					r.setLong(i, v)
				}
			case schema.Reference:
				if v, ok := state.ReadOrdinalByIndex(ordinal, j); ok {
					r.setReference(i, v)
				}
			case schema.Boolean:
				if v, ok := state.ReadBoolByIndex(ordinal, j); ok {
					r.setBoolean(i, v)
				}
			case schema.Float:
				// The null sentinel is a NaN; never store it as a value.
				if v, ok := state.ReadFloatByIndex(ordinal, j); ok && math.Float32bits(v) != NullFloatBits {
					r.values[i] = binary.BigEndian.AppendUint32(r.value(i), math.Float32bits(v))
				}
			case schema.Double:
				if v, ok := state.ReadDoubleByIndex(ordinal, j); ok && math.Float64bits(v) != NullDoubleBits {
					r.values[i] = binary.BigEndian.AppendUint64(r.value(i), math.Float64bits(v))
				}
			case schema.String:
				if v, ok := state.ReadStringByIndex(ordinal, j); ok {
					r.setString(i, v)
				}
			case schema.Bytes:
				if v, ok := state.ReadBytesByIndex(ordinal, j); ok {
					r.setBytes(i, append([]byte{}, v...))
				}
			}
		}
		return append(b, r.serialize()...)
	})
}

func sameField(a, b schema.Field) bool {
	return a.Type == b.Type && a.ReferencedType == b.ReferencedType
}

// fieldTypeName is a field's type as the schema language spells it: the
// referenced type's name for a reference.
func fieldTypeName(f schema.Field) string {
	if f.Type == schema.Reference {
		return f.ReferencedType
	}
	return strings.ToLower(string(f.Type))
}

// restoredObjects keeps the ordinals of an object type restored under a
// schema with fields the read state lacks, in the first cycle after the
// restore.
//
// The restored records hold null in those fields, while a record added in
// that cycle usually sets them, and so differs from every restored record:
// without more, every record would get a new ordinal, and the first delta
// would remove and add the whole type again, and every record referring to
// it. Java (HollowTypeWriteState.reuseOrdinalFromRestoredState) looks such
// a record up among the restored records by the fields both schemas have,
// and gives it the ordinal of the one it matches, unless a record of the
// cycle took that ordinal already. The same is done here: the record looked
// up is the new one with the lacking fields null, in the type's own ordinal
// map, and a record that takes over an ordinal supersedes the restored one
// in the map.
//
// Adds to such a type are serialized during that cycle. Every other type,
// and every later cycle, keeps the map's concurrent path: typeState.addIn
// only checks that restored is nil.
type restoredObjects struct {
	lacking []bool // per field of the engine's schema: null in every restored record

	mu sync.Mutex
	// claimed holds the ordinals an add of this cycle took.
	claimed bitSet
	// superseded holds the restored records another record took the
	// ordinal of, for ResetToLastPrepareForNextCycle to put back.
	superseded []supersededRecord
	form       []byte // scratch: a record with the lacking fields null
}

type supersededRecord struct {
	ordinal int32
	record  []byte
}

// assign finds or assigns the ordinal of the serialized object record rec,
// for typeState.addIn: the record's own if the map holds it, else that of
// the restored record it equals in the fields the read state has (when the
// restored record is still there and no add of the cycle took its
// ordinal), else a new one.
func (r *restoredObjects) assign(ts *typeState, rec []byte, want uint64) (int32, error) {
	r.mu.Lock()
	defer r.mu.Unlock()
	m := ts.ords
	if m.get(rec) < 0 {
		r.form = restoredForm(r.form[:0], rec, ts.layout.types, r.lacking)
		if !bytes.Equal(r.form, rec) {
			if o := m.get(r.form); o >= 0 && ts.previous.get(o) && !r.claimed.get(o) {
				ok, err := m.supersede(o, r.form, rec, &ts.current, &ts.engine.phase, want)
				if err != nil {
					return -1, err
				}
				if ok {
					r.claimed.set(o)
					r.superseded = append(r.superseded, supersededRecord{o, bytes.Clone(r.form)})
					return o, nil
				}
			}
		}
	}
	o, _, err := m.getOrAssignGuarded(rec, &ts.current, &ts.engine.phase, want)
	if err == nil {
		r.claimed.set(o)
	}
	return o, err
}

// reset undoes the cycle's adds after the type's map was compacted to the
// previous cycle's records: every superseded restored record is stored
// under its ordinal again. Exclusive.
func (r *restoredObjects) reset(ts *typeState) {
	for _, s := range r.superseded {
		if rec := ts.ords.record(s.ordinal); rec != nil {
			_, _ = ts.ords.supersede(s.ordinal, bytes.Clone(rec), s.record, nil, nil, 0)
		}
	}
	r.superseded = r.superseded[:0]
	r.claimed.clearAll()
}

// restoredForm appends rec, an object record of fields of types, with the
// fields lacking marks null.
func restoredForm(dst, rec []byte, types []schema.FieldType, lacking []bool) []byte {
	pos := 0
	for i, t := range types {
		end := skipField(rec, pos, t)
		if lacking[i] {
			dst = appendNull(dst, t)
		} else {
			dst = append(dst, rec[pos:end]...)
		}
		pos = end
	}
	return dst
}
