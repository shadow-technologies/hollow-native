// SPDX-License-Identifier: Apache-2.0

package write

import (
	"cmp"
	"encoding/binary"
	"errors"
	"fmt"
	"maps"
	"math"
	"math/bits"
	"slices"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// ErrFilteredState is returned when an engine is restored from a read state
// that was read with a type filter. Such a state lacks records the
// published state holds, so the delta of the next cycle would add the
// records of a left-out type again at ordinals consumers already use, and
// leave their old records in place.
var ErrFilteredState = errors.New("restore needs the whole published state: the read state was read with a type filter")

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
// from the read state's is restored field by field, by name. A type with a
// fixed shard count must match the read state's.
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
	if ts.schema.Kind != t.Schema.Kind {
		return fmt.Errorf("kind %v in the engine, %v in the read state", ts.schema.Kind, t.Schema.Kind)
	}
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
// read state lacks, or holds with a different type, are null.
func (ts *typeState) restoreObjects(state *read.ObjectState) error {
	fields := ts.layout.schema.Fields
	source := make([]int, len(fields))
	for i, f := range fields {
		source[i] = -1
		if j := state.FieldIndex(f.Name); j >= 0 && sameField(state.Schema.Fields[j], f) {
			source[i] = j
		}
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
