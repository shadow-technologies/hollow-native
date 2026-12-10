// SPDX-License-Identifier: Apache-2.0

package write

import (
	"encoding/binary"
	"fmt"
	"math"

	"github.com/shadow-technologies/hollow-native/go/schema"
)

// Record is an object record given as field name to value, a convenience
// for tests and tools; ObjectRecord is the efficient way to add records.
//
// Values: int fields take int32 (or int, int64 in range), long fields int64
// (or int, int32), float fields float32 (or float64), double fields float64
// (or float32), boolean fields bool, string fields string, bytes fields
// []byte, and reference fields the referenced ordinal as Ref (or int32,
// int). An absent field or a nil value is null.
type Record map[string]any

// Add adds an object record given as a [Record] and returns its ordinal, as
// [Engine.AddObject] does. It returns an error if the type is not a
// registered object type, if a value does not fit its field (see [Record]),
// or [ErrNotAcceptingRecords] after the cycle's first blob was written.
func (e *Engine) Add(typeName string, record Record) (int32, error) {
	ts, err := e.acceptingType(typeName)
	if err != nil {
		return -1, err
	}
	if ts.layout == nil {
		return -1, fmt.Errorf("type %s is a %v, not an object", typeName, ts.schema.Kind)
	}
	r := newObjectRecord(ts.layout)
	r.bound = ts
	if err := r.setRecord(record); err != nil {
		return -1, err
	}
	return e.AddObject(r)
}

// AddString adds a record of the conventional type String { string value; },
// registering that type if needed, and returns its ordinal.
func (e *Engine) AddString(value string) (int32, error) {
	if e.typeState("String") == nil {
		s, err := schema.Object("String", []schema.Field{{Name: "value", Type: schema.String}})
		if err != nil {
			return -1, err
		}
		if err := e.AddType(s); err != nil {
			return -1, err
		}
	}
	return e.Add("String", Record{"value": value})
}

// setRecord sets the fields of a Record.
func (r *ObjectRecord) setRecord(record Record) error {
	for name, value := range record {
		i, ok := r.layout.index[name]
		if !ok {
			return fmt.Errorf("type %s has no field %s", r.layout.schema.Name, name)
		}
		if value == nil {
			continue
		}
		if err := r.setAny(i, value); err != nil {
			return fmt.Errorf("field %s.%s: %w", r.layout.schema.Name, name, err)
		}
	}
	return nil
}

func (r *ObjectRecord) setAny(i int, value any) error {
	switch t := r.layout.types[i]; t {
	case schema.Int:
		v, ok := toInt64(value)
		if !ok || v < math.MinInt32 || v > math.MaxInt32 {
			return fmt.Errorf("int field cannot hold %T %v", value, value)
		}
		r.setInt(i, int32(v))
	case schema.Long:
		v, ok := toInt64(value)
		if !ok {
			return fmt.Errorf("long field cannot hold %T", value)
		}
		r.setLong(i, v)
	case schema.Reference:
		var v int64
		switch x := value.(type) {
		case Ref:
			v = int64(x)
		default:
			var ok bool
			if v, ok = toInt64(value); !ok {
				return fmt.Errorf("reference field cannot hold %T", value)
			}
		}
		if v > math.MaxInt32 {
			return fmt.Errorf("reference ordinal %d out of range", v)
		}
		r.setReference(i, int32(v))
	case schema.Float:
		switch x := value.(type) {
		case float32:
			r.setFloat(i, x)
		case float64:
			r.setFloat(i, float32(x))
		default:
			return fmt.Errorf("float field cannot hold %T", value)
		}
	case schema.Double:
		switch x := value.(type) {
		case float64:
			r.setDouble(i, x)
		case float32:
			r.setDouble(i, float64(x))
		default:
			return fmt.Errorf("double field cannot hold %T", value)
		}
	case schema.Boolean:
		x, ok := value.(bool)
		if !ok {
			return fmt.Errorf("boolean field cannot hold %T", value)
		}
		r.setBoolean(i, x)
	case schema.String:
		x, ok := value.(string)
		if !ok {
			return fmt.Errorf("string field cannot hold %T", value)
		}
		r.setString(i, x)
	case schema.Bytes:
		x, ok := value.([]byte)
		if !ok {
			return fmt.Errorf("bytes field cannot hold %T", value)
		}
		r.setBytes(i, x)
	default:
		return fmt.Errorf("unsupported field type %s", t)
	}
	return nil
}

func toInt64(value any) (int64, bool) {
	switch x := value.(type) {
	case int:
		return int64(x), true
	case int8:
		return int64(x), true
	case int16:
		return int64(x), true
	case int32:
		return int64(x), true
	case int64:
		return x, true
	case uint8:
		return int64(x), true
	case uint16:
		return int64(x), true
	case uint32:
		return int64(x), true
	}
	return 0, false
}

// decodeRecord converts a serialized object record back into a Record
// (references as Ref, null fields omitted).
func (l *objectLayout) decodeRecord(rec []byte) Record {
	out := make(Record, len(l.types))
	pos := 0
	for i, t := range l.types {
		name := l.schema.Fields[i].Name
		switch t {
		case schema.Float:
			if bits := binary.BigEndian.Uint32(rec[pos:]); bits != NullFloatBits {
				out[name] = math.Float32frombits(bits)
			}
			pos += 4
			continue
		case schema.Double:
			if bits := binary.BigEndian.Uint64(rec[pos:]); bits != NullDoubleBits {
				out[name] = math.Float64frombits(bits)
			}
			pos += 8
			continue
		}
		if rec[pos] == nullByte {
			pos++
			continue
		}
		switch t {
		case schema.Boolean:
			out[name] = rec[pos] == 1
			pos++
		case schema.Int:
			v, next := readVarUint(rec, pos)
			out[name] = unZigZagInt(uint32(v))
			pos = next
		case schema.Long:
			v, next := readVarUint(rec, pos)
			out[name] = unZigZagLong(v)
			pos = next
		case schema.Reference:
			v, next := readVarInt(rec, pos)
			out[name] = Ref(v)
			pos = next
		case schema.String:
			n, next := readVarUint(rec, pos)
			out[name] = decodeHollowString(rec[next : next+int(n)])
			pos = next + int(n)
		case schema.Bytes:
			n, next := readVarUint(rec, pos)
			out[name] = append([]byte{}, rec[next:next+int(n)]...)
			pos = next + int(n)
		}
	}
	return out
}

// Lookup returns the ordinal of an object record identical to record in the
// state being produced or the previous one, or -1 if there is none. It
// returns an error if the type is not a registered object type or if record
// has a field the type does not have or a value that does not fit its field.
func (e *Engine) Lookup(typeName string, record Record) (int32, error) {
	ts := e.typeState(typeName)
	if ts == nil || ts.layout == nil {
		return -1, fmt.Errorf("object type %s is not registered", typeName)
	}
	r := newObjectRecord(ts.layout)
	if err := r.setRecord(record); err != nil {
		return -1, err
	}
	return ts.ords.get(r.serialize()), nil
}

// ObjectRecordAt returns the object record a type holds at an ordinal of the
// state being produced or the previous state.
func (e *Engine) ObjectRecordAt(typeName string, ordinal int32) (Record, bool) {
	ts := e.typeState(typeName)
	if ts == nil || ts.layout == nil {
		return nil, false
	}
	rec := ts.ords.recordShared(ordinal)
	if rec == nil {
		return nil, false
	}
	return ts.layout.decodeRecord(rec), true
}
