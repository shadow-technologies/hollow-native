// SPDX-License-Identifier: Apache-2.0

package write

import (
	"encoding/binary"
	"errors"

	hollowenc "github.com/shadow-technologies/hollow-native/go/internal/encoding"
	"github.com/shadow-technologies/hollow-native/go/internal/keypath"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// keyHasher hashes records by the fields of a set's or map's hash key, the
// way Java's HollowWriteStateEnginePrimaryKeyHasher places elements in a
// hashed set or map: hash = hash*31 ^ HashInt(fieldHash) over the key's
// field paths, reading the records from the write engine.
type keyHasher struct {
	paths [][]keyStep
}

// keyStep is one field of a key field path: the object type it is read from
// and the field's position.
type keyStep struct {
	ts    *typeState
	field int
}

// newKeyHasher resolves the hash key of a set or map whose elements (keys)
// are of elementType. It returns nil when the key cannot be bound to the
// engine's types (Java logs a warning and falls back to ordinal hashing).
func (e *Engine) newKeyHasher(elementType string, hashKey []string) (*keyHasher, error) {
	if len(hashKey) == 0 {
		return nil, nil
	}
	h := &keyHasher{}
	for _, path := range hashKey {
		steps, err := e.resolveKeyPath(elementType, path)
		if errors.Is(err, keypath.ErrNotBindable) {
			return nil, nil
		}
		if err != nil {
			return nil, err
		}
		h.paths = append(h.paths, steps)
	}
	return h, nil
}

// resolveKeyPath binds a primary-key style field path to the engine's
// types (see [keypath.Resolve]).
func (e *Engine) resolveKeyPath(typeName, path string) ([]keyStep, error) {
	resolved, _, err := keypath.Resolve(func(name string) (schema.Schema, bool) {
		if ts := e.types[name]; ts != nil {
			return ts.schema, true
		}
		return schema.Schema{}, false
	}, typeName, path)
	if err != nil {
		return nil, err
	}
	steps := make([]keyStep, len(resolved))
	for i, r := range resolved {
		steps[i] = keyStep{ts: e.types[r.Type], field: r.Field}
	}
	return steps, nil
}

// hash returns the key hash of the record at ordinal of the element type.
func (h *keyHasher) hash(ordinal int32) int32 {
	var hash int32
	for _, path := range h.paths {
		hash *= 31
		hash ^= hashPath(path, ordinal)
	}
	return hash
}

func hashPath(path []keyStep, ordinal int32) int32 {
	last := len(path) - 1
	for _, step := range path[:last] {
		rec, pos := fieldPosition(step, ordinal)
		if rec == nil || rec[pos] == nullByte {
			return hollowenc.HashInt(0)
		}
		ordinal, _ = readVarInt(rec, pos)
	}
	step := path[last]
	rec, pos := fieldPosition(step, ordinal)
	if rec == nil {
		return hollowenc.HashInt(0)
	}
	return hollowenc.HashInt(fieldHashCode(step.ts.layout.types[step.field], rec, pos))
}

// fieldPosition returns a record's bytes and the position of a field in it.
func fieldPosition(step keyStep, ordinal int32) ([]byte, int) {
	rec := step.ts.ords.record(ordinal)
	if rec == nil {
		return nil, 0
	}
	pos := 0
	for _, t := range step.ts.layout.types[:step.field] {
		pos = skipField(rec, pos, t)
	}
	return rec, pos
}

// fieldHashCode hashes one serialized field value as Java's hasher does
// (HollowWriteStateEnginePrimaryKeyHasher.fieldHashCode). Java cannot hash a
// null string, bytes or reference; Go hashes them as 0.
func fieldHashCode(t schema.FieldType, rec []byte, pos int) int32 {
	switch t {
	case schema.Boolean:
		switch rec[pos] {
		case nullByte:
			return 0
		case 1:
			return 1231
		default:
			return 1237
		}
	case schema.Float:
		return int32(binary.BigEndian.Uint32(rec[pos:]))
	case schema.Double:
		bits := binary.BigEndian.Uint64(rec[pos:])
		return int32(bits ^ bits>>32)
	}
	if rec[pos] == nullByte {
		return 0
	}
	switch t {
	case schema.Int:
		v, _ := readVarUint(rec, pos)
		return unZigZagInt(uint32(v))
	case schema.Long:
		v, _ := readVarUint(rec, pos)
		l := uint64(unZigZagLong(v))
		return int32(l ^ l>>32)
	case schema.String:
		n, p := readVarUint(rec, pos)
		return javaStringHash(rec[p : p+int(n)])
	case schema.Bytes:
		n, p := readVarUint(rec, pos)
		return hollowenc.HashBytes(rec[p : p+int(n)])
	default: // reference
		v, _ := readVarInt(rec, pos)
		return v
	}
}
