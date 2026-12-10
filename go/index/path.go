// SPDX-License-Identifier: Apache-2.0

package index

import (
	"fmt"
	"math"
	"strings"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// segment is one bound segment of a field path: a field of an object type,
// or the element of a list or set, or the key or value of a map.
type segment struct {
	owner    string      // the type the segment belongs to
	kind     schema.Kind // the owner's kind
	name     string
	field    int              // object segments: the field's position
	typ      schema.FieldType // object segments: the field's type
	children string           // the type the segment leads to ("" for a value field)
}

// parsePath binds a dotted field path to the schemas of engine, as Java's
// FieldPaths.createFieldPath does. traverse allows list, set and map
// segments (hash indexes); autoExpand extends a path that ends at a
// reference into the referenced type: through a type with a single field,
// or through a type's single-field primary key (primary keys).
func parsePath(engine read.Engine, root, path string, autoExpand, traverse bool) ([]segment, error) {
	var names []string
	if path != "" {
		names = strings.Split(path, ".")
	}
	var segs []segment
	typeName := root
	for i, name := range names {
		typ, ok := engine.Type(typeName)
		if !ok {
			return nil, fmt.Errorf("field path %q of type %s: type %s, reached by %q, is not in the state",
				path, root, typeName, strings.Join(names[:i], "."))
		}
		s := typ.Schema
		seg := segment{owner: s.Name, kind: s.Kind, name: name}
		switch {
		case s.Kind == schema.ObjectKind:
			seg.field = fieldPosition(s, name)
			if seg.field < 0 {
				return nil, fmt.Errorf("field path %q of type %s: type %s has no field %s", path, root, s.Name, name)
			}
			f := s.Fields[seg.field]
			seg.typ = f.Type
			if f.Type == schema.Reference {
				seg.children = f.ReferencedType
			}
		case !traverse:
			return nil, fmt.Errorf("field path %q of type %s: %s is a %s and cannot be traversed", path, root, s.Name, s.Kind)
		case s.Kind == schema.ListKind || s.Kind == schema.SetKind:
			if name != "element" {
				return nil, fmt.Errorf("field path %q of type %s: %s %s has no %q, only \"element\"", path, root, s.Kind, s.Name, name)
			}
			seg.children = s.Element
		default: // map
			switch name {
			case "key":
				seg.children = s.Key
			case "value":
				seg.children = s.Value
			default:
				return nil, fmt.Errorf("field path %q of type %s: map %s has no %q, only \"key\" and \"value\"", path, root, s.Name, name)
			}
		}
		segs = append(segs, seg)
		typeName = seg.children
		if i < len(names)-1 && typeName == "" {
			return nil, fmt.Errorf("field path %q of type %s: %s.%s is a value and cannot be traversed", path, root, s.Name, name)
		}
	}
	if !autoExpand {
		return segs, nil
	}
	for typeName != "" {
		typ, ok := engine.Type(typeName)
		if !ok {
			return nil, fmt.Errorf("field path %q of type %s cannot be expanded: type %s is not in the state", path, root, typeName)
		}
		s := typ.Schema
		switch {
		case s.Kind != schema.ObjectKind:
			return nil, fmt.Errorf("field path %q of type %s cannot be expanded through %s %s", path, root, s.Kind, s.Name)
		case len(s.Fields) == 1:
			f := s.Fields[0]
			seg := segment{owner: s.Name, kind: s.Kind, name: f.Name, typ: f.Type}
			if f.Type == schema.Reference {
				seg.children = f.ReferencedType
			}
			segs = append(segs, seg)
			typeName = seg.children
		case len(s.PrimaryKey) == 1:
			more, err := parsePath(engine, s.Name, s.PrimaryKey[0], true, false)
			if err != nil {
				return nil, fmt.Errorf("field path %q of type %s cannot be expanded through the primary key of %s: %w", path, root, s.Name, err)
			}
			return append(segs, more...), nil
		default:
			return nil, fmt.Errorf("field path %q of type %s cannot be expanded: %s has more than one field and no single-field primary key", path, root, s.Name)
		}
	}
	return segs, nil
}

func fieldPosition(s schema.Schema, name string) int {
	for i, f := range s.Fields {
		if f.Name == name {
			return i
		}
	}
	return -1
}

// objectState returns the state of an object type of engine.
func objectState(engine read.Engine, name string) (*read.ObjectState, error) {
	typ, ok := engine.Type(name)
	if !ok || typ.Object == nil {
		return nil, fmt.Errorf("object type %s not found", name)
	}
	return typ.Object, nil
}

// refStep follows a REFERENCE field.
type refStep struct {
	state *read.ObjectState
	field int
}

// fieldReader reads one key field of a record: it follows references from a
// starting ordinal and reads the final field. A reader without a final state
// yields the starting ordinal itself (a hash index field that ends at a
// collection element).
type fieldReader struct {
	steps []refStep
	state *read.ObjectState
	field int
	kind  fieldKind
}

// bindReader builds a reader for object segments, starting at the type of
// segs[0], with the type states of engine.
func bindReader(engine read.Engine, segs []segment) (fieldReader, error) {
	if len(segs) == 0 {
		return fieldReader{kind: kindRef}, nil
	}
	var r fieldReader
	for i, seg := range segs {
		state, err := objectState(engine, seg.owner)
		if err != nil {
			return fieldReader{}, err
		}
		if i < len(segs)-1 {
			r.steps = append(r.steps, refStep{state: state, field: seg.field})
			continue
		}
		kind, ok := kindOf(seg.typ)
		if !ok {
			return fieldReader{}, fmt.Errorf("field %s.%s has unsupported type %s", seg.owner, seg.name, seg.typ)
		}
		r.state, r.field, r.kind = state, seg.field, kind
	}
	return r, nil
}

// sameShape reports whether two readers read the same fields (of possibly
// different states).
func (r *fieldReader) sameShape(o *fieldReader) bool {
	if len(r.steps) != len(o.steps) || r.field != o.field || r.kind != o.kind || (r.state == nil) != (o.state == nil) {
		return false
	}
	for i := range r.steps {
		if r.steps[i].field != o.steps[i].field {
			return false
		}
	}
	return true
}

// read reads the field for the record at ordinal into v. It returns false
// when a reference on the way is null.
func (r *fieldReader) read(ordinal int32, v *keyValue) bool {
	for i := range r.steps {
		next, ok := r.steps[i].state.ReadOrdinalByIndex(ordinal, r.steps[i].field)
		if !ok {
			return false
		}
		ordinal = next
	}
	if r.state == nil {
		v.bits = uint64(int64(ordinal))
		return true
	}
	s, f := r.state, r.field
	switch r.kind {
	case kindInt:
		n, ok := s.ReadIntByIndex(ordinal, f)
		if !ok {
			n = math.MinInt32
		}
		v.bits = uint64(int64(n))
	case kindLong:
		n, ok := s.ReadLongByIndex(ordinal, f)
		if !ok {
			n = math.MinInt64
		}
		v.bits = uint64(n)
	case kindRef:
		n, ok := s.ReadOrdinalByIndex(ordinal, f)
		if !ok {
			n = -1
		}
		v.bits = uint64(int64(n))
	case kindBool:
		b, ok := s.ReadBoolByIndex(ordinal, f)
		switch {
		case !ok:
			v.bits = nullBool
		case b:
			v.bits = 1
		default:
			v.bits = 0
		}
	case kindFloat:
		x, ok := s.ReadFloatByIndex(ordinal, f)
		if !ok || x != x {
			v.bits = canonicalNaN32
		} else {
			v.bits = uint64(math.Float32bits(x))
		}
	case kindDouble:
		x, ok := s.ReadDoubleByIndex(ordinal, f)
		if !ok || x != x {
			v.bits = canonicalNaN64
		} else {
			v.bits = math.Float64bits(x)
		}
	default:
		raw, ok := s.VarBytes(ordinal, f)
		v.raw, v.null, v.isStr = raw, !ok, false
	}
	return true
}

// object returns the field's value as Java's HollowReadFieldUtils
// fieldValueObject does: nil for null, and also for the values Hollow reads
// nulls as (Integer.MIN_VALUE, Long.MIN_VALUE, NaN, a negative ordinal).
func (r *fieldReader) object(ordinal int32) any {
	var v keyValue
	if !r.read(ordinal, &v) {
		return nil
	}
	switch r.kind {
	case kindInt:
		if n := int32(v.bits); n != math.MinInt32 {
			return n
		}
	case kindLong:
		if n := int64(v.bits); n != math.MinInt64 {
			return n
		}
	case kindRef:
		if n := int32(v.bits); n >= 0 {
			return n
		}
	case kindBool:
		if v.bits != nullBool {
			return v.bits == 1
		}
	case kindFloat:
		if v.bits != canonicalNaN32 {
			return math.Float32frombits(uint32(v.bits))
		}
	case kindDouble:
		if v.bits != canonicalNaN64 {
			return math.Float64frombits(v.bits)
		}
	case kindString:
		if !v.null {
			s, ok := r.state.ReadStringByIndex(r.finalOrdinal(ordinal), r.field)
			if ok {
				return s
			}
		}
	case kindBytes:
		if !v.null {
			return append([]byte{}, v.raw...)
		}
	}
	return nil
}

// finalOrdinal returns the ordinal of the record holding the final field.
func (r *fieldReader) finalOrdinal(ordinal int32) int32 {
	for i := range r.steps {
		ordinal, _ = r.steps[i].state.ReadOrdinalByIndex(ordinal, r.steps[i].field)
	}
	return ordinal
}

// pathString renders segments as a dotted path.
func pathString(segs []segment) string {
	names := make([]string, len(segs))
	for i, s := range segs {
		names[i] = s.name
	}
	return strings.Join(names, ".")
}
