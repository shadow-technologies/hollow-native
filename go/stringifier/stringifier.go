// SPDX-License-Identifier: Apache-2.0

package stringifier

import (
	"fmt"
	"sort"
	"strconv"
	"strings"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// Object renders the record at ordinal of the object type typeName, with
// the records it references, on one line (see the package documentation for
// the format). It returns an error if engine has no object type typeName. An
// ordinal that holds no record renders with every field null.
func Object(engine read.Engine, typeName string, ordinal int32) (string, error) {
	typ, ok := engine.Type(typeName)
	if !ok || typ.Object == nil {
		return "", fmt.Errorf("object type %s not found", typeName)
	}
	return object(engine, typ, ordinal), nil
}

func object(engine read.Engine, typ read.TypeState, ordinal int32) string {
	var b strings.Builder
	b.WriteString(typ.Schema.Name)
	b.WriteString("(")
	b.WriteString(fmt.Sprint(ordinal))
	b.WriteString("){")
	for i, field := range typ.Schema.Fields {
		if i > 0 {
			b.WriteString(", ")
		}
		b.WriteString(field.Name)
		b.WriteString(":")
		b.WriteString(fieldValue(engine, typ.Object, ordinal, field))
	}
	b.WriteString("}")
	return b.String()
}

func fieldValue(engine read.Engine, obj *read.ObjectState, ordinal int32, field schema.Field) string {
	switch field.Type {
	case schema.Reference:
		ref, ok := obj.ReadOrdinal(ordinal, field.Name)
		if !ok {
			return "null"
		}
		refType, ok := engine.Type(field.ReferencedType)
		if !ok {
			return fmt.Sprintf("%s(%d)", field.ReferencedType, ref)
		}
		switch {
		case refType.Object != nil:
			return object(engine, refType, ref)
		case refType.List != nil:
			return list(engine, refType, ref)
		case refType.Set != nil:
			return set(engine, refType, ref)
		case refType.Map != nil:
			return hollowMap(engine, refType, ref)
		default:
			return fmt.Sprintf("%s(%d)", field.ReferencedType, ref)
		}
	case schema.Int:
		v, ok := obj.ReadInt(ordinal, field.Name)
		if !ok {
			return "null"
		}
		return fmt.Sprint(v)
	case schema.Long:
		v, ok := obj.ReadLong(ordinal, field.Name)
		if !ok {
			return "null"
		}
		return fmt.Sprint(v)
	case schema.Boolean:
		v, ok := obj.ReadBool(ordinal, field.Name)
		if !ok {
			return "null"
		}
		return fmt.Sprint(v)
	case schema.Float:
		v, ok := obj.ReadFloat(ordinal, field.Name)
		if !ok {
			return "null"
		}
		return fmt.Sprint(v)
	case schema.Double:
		v, ok := obj.ReadDouble(ordinal, field.Name)
		if !ok {
			return "null"
		}
		return fmt.Sprint(v)
	case schema.String:
		v, ok := obj.ReadString(ordinal, field.Name)
		if !ok {
			return "null"
		}
		return fmt.Sprintf("%q", v)
	case schema.Bytes:
		v, ok := obj.ReadBytes(ordinal, field.Name)
		if !ok {
			return "null"
		}
		return bytesText(v)
	default:
		return "<unsupported>"
	}
}

// bytesText renders a BYTES value as Java's Arrays.toString(byte[]) does:
// the signed values of the bytes, "[1, 2, -3]".
func bytesText(v []byte) string {
	b := make([]byte, 0, 2+5*len(v))
	b = append(b, '[')
	for i, c := range v {
		if i > 0 {
			b = append(b, ", "...)
		}
		b = strconv.AppendInt(b, int64(int8(c)), 10)
	}
	return string(append(b, ']'))
}

func list(engine read.Engine, typ read.TypeState, ordinal int32) string {
	parts := make([]string, 0)
	for _, element := range typ.List.Elements(ordinal) {
		parts = append(parts, refValue(engine, typ.Schema.Element, element))
	}
	return "[" + strings.Join(parts, ", ") + "]"
}

func set(engine read.Engine, typ read.TypeState, ordinal int32) string {
	parts := make([]string, 0)
	for _, element := range typ.Set.Elements(ordinal) {
		parts = append(parts, refValue(engine, typ.Schema.Element, element))
	}
	sort.Strings(parts)
	return "{" + strings.Join(parts, ", ") + "}"
}

func hollowMap(engine read.Engine, typ read.TypeState, ordinal int32) string {
	parts := make([]string, 0)
	for _, entry := range typ.Map.Entries(ordinal) {
		parts = append(parts, refValue(engine, typ.Schema.Key, entry.KeyOrdinal)+":"+refValue(engine, typ.Schema.Value, entry.ValueOrdinal))
	}
	sort.Strings(parts)
	return "{" + strings.Join(parts, ", ") + "}"
}

func refValue(engine read.Engine, typeName string, ordinal int32) string {
	typ, ok := engine.Type(typeName)
	if !ok || typ.Object == nil {
		return fmt.Sprintf("%s(%d)", typeName, ordinal)
	}
	return object(engine, typ, ordinal)
}
