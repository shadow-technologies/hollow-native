package index

import (
	"fmt"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

type FieldIndex struct {
	engine         read.Engine
	typ            read.TypeState
	fields         []string
	fieldPathParts [][]string
	matches        map[string][]int32
}

func NewFieldIndex(engine read.Engine, typeName string, fields ...string) (*FieldIndex, error) {
	typ, ok := engine.Type(typeName)
	if !ok || typ.Object == nil {
		return nil, fmt.Errorf("object type %s not found", typeName)
	}
	idx := &FieldIndex{
		engine:         engine,
		typ:            typ,
		fields:         append([]string(nil), fields...),
		fieldPathParts: make([][]string, len(fields)),
		matches:        make(map[string][]int32, int(typ.Object.MaxOrdinal)+1),
	}
	if typ.Object.MaxOrdinal < 0 {
		idx.matches = make(map[string][]int32)
	}
	for idxField, field := range fields {
		idx.fieldPathParts[idxField] = splitPath(field)
	}
	for ordinal := int32(0); ordinal <= typ.Object.MaxOrdinal; ordinal++ {
		if !typ.Object.IsPopulated(ordinal) {
			continue
		}
		key, ok := fieldKeyFromPaths(engine, typ, ordinal, idx.fieldPathParts)
		if ok {
			idx.matches[key] = append(idx.matches[key], ordinal)
		}
	}
	return idx, nil
}

func (i *FieldIndex) Find(values ...any) []int32 {
	if len(values) != len(i.fields) {
		return nil
	}
	return append([]int32(nil), i.matches[keyFromValues(values)]...)
}

func fieldKey(engine read.Engine, typ read.TypeState, ordinal int32, fields []string) (string, bool) {
	fieldPaths := make([][]string, len(fields))
	for idx, field := range fields {
		fieldPaths[idx] = splitPath(field)
	}
	return fieldKeyFromPaths(engine, typ, ordinal, fieldPaths)
}

func fieldKeyFromPaths(engine read.Engine, typ read.TypeState, ordinal int32, fieldPaths [][]string) (string, bool) {
	parts := make([]string, len(fieldPaths))
	for idx, path := range fieldPaths {
		values, ok := resolveFieldPathValues(engine, typ, ordinal, path)
		if !ok || len(values) != 1 {
			return "", false
		}
		parts[idx] = keyPart(values[0])
	}
	return keyFromParts(parts), true
}

func ResolveFieldPath(engine read.Engine, typ read.TypeState, ordinal int32, fieldPath string) (any, bool) {
	values, ok := ResolveFieldPathAll(engine, typ, ordinal, fieldPath)
	if !ok || len(values) != 1 {
		return nil, false
	}
	return values[0], true
}

func ResolveFieldPathAll(engine read.Engine, typ read.TypeState, ordinal int32, fieldPath string) ([]any, bool) {
	return resolveFieldPathValues(engine, typ, ordinal, splitPath(fieldPath))
}

func resolveFieldPathValues(engine read.Engine, typ read.TypeState, ordinal int32, path []string) ([]any, bool) {
	if len(path) == 0 {
		return nil, false
	}
	switch {
	case typ.Object != nil:
		return resolveObjectFieldPathValues(engine, typ, ordinal, path)
	case typ.List != nil:
		return resolveListFieldPathValues(engine, typ, ordinal, path)
	case typ.Set != nil:
		return resolveSetFieldPathValues(engine, typ, ordinal, path)
	case typ.Map != nil:
		return resolveMapFieldPathValues(engine, typ, ordinal, path)
	default:
		return nil, false
	}
}

func resolveObjectFieldPathValues(engine read.Engine, typ read.TypeState, ordinal int32, path []string) ([]any, bool) {
	field := path[0]
	fieldIdx := typ.Object.FieldIndex(field)
	if fieldIdx < 0 {
		return nil, false
	}
	fieldSchema := typ.Object.Schema.Fields[fieldIdx]
	if len(path) > 1 {
		if fieldSchema.Type != schema.Reference {
			return nil, false
		}
		refOrdinal, ok := typ.Object.ReadOrdinal(ordinal, field)
		if !ok {
			return nil, false
		}
		refType, ok := engine.Type(fieldSchema.ReferencedType)
		if !ok {
			return nil, false
		}
		return resolveFieldPathValues(engine, refType, refOrdinal, path[1:])
	}
	switch fieldSchema.Type {
	case schema.Int:
		value, ok := typ.Object.ReadInt(ordinal, field)
		if !ok {
			return nil, false
		}
		return []any{value}, true
	case schema.Long:
		value, ok := typ.Object.ReadLong(ordinal, field)
		if !ok {
			return nil, false
		}
		return []any{value}, true
	case schema.String:
		value, ok := typ.Object.ReadString(ordinal, field)
		if !ok {
			return nil, false
		}
		return []any{value}, true
	case schema.Boolean:
		value, ok := typ.Object.ReadBool(ordinal, field)
		if !ok {
			return nil, false
		}
		return []any{value}, true
	case schema.Float:
		value, ok := typ.Object.ReadFloat(ordinal, field)
		if !ok {
			return nil, false
		}
		return []any{value}, true
	case schema.Double:
		value, ok := typ.Object.ReadDouble(ordinal, field)
		if !ok {
			return nil, false
		}
		return []any{value}, true
	case schema.Bytes:
		value, ok := typ.Object.ReadBytes(ordinal, field)
		if !ok {
			return nil, false
		}
		return []any{value}, true
	case schema.Reference:
		value, ok := typ.Object.ReadOrdinal(ordinal, field)
		if !ok {
			return nil, false
		}
		return []any{value}, true
	default:
		return nil, false
	}
}

func resolveListFieldPathValues(engine read.Engine, typ read.TypeState, ordinal int32, path []string) ([]any, bool) {
	remaining := path
	if len(remaining) > 0 && remaining[0] == "element" {
		remaining = remaining[1:]
	}
	elements := typ.List.Elements(ordinal)
	if len(elements) == 0 {
		return nil, false
	}
	if len(remaining) == 0 {
		values := make([]any, len(elements))
		for idx, element := range elements {
			values[idx] = element
		}
		return values, true
	}
	elementType, ok := engine.Type(typ.Schema.Element)
	if !ok {
		return nil, false
	}
	values := make([]any, 0, len(elements))
	for _, element := range elements {
		resolved, ok := resolveFieldPathValues(engine, elementType, element, remaining)
		if !ok {
			continue
		}
		values = append(values, resolved...)
	}
	if len(values) == 0 {
		return nil, false
	}
	return values, true
}

func resolveSetFieldPathValues(engine read.Engine, typ read.TypeState, ordinal int32, path []string) ([]any, bool) {
	remaining := path
	if len(remaining) > 0 && remaining[0] == "element" {
		remaining = remaining[1:]
	}
	elements := typ.Set.Elements(ordinal)
	if len(elements) == 0 {
		return nil, false
	}
	if len(remaining) == 0 {
		values := make([]any, len(elements))
		for idx, element := range elements {
			values[idx] = element
		}
		return values, true
	}
	elementType, ok := engine.Type(typ.Schema.Element)
	if !ok {
		return nil, false
	}
	values := make([]any, 0, len(elements))
	for _, element := range elements {
		resolved, ok := resolveFieldPathValues(engine, elementType, element, remaining)
		if !ok {
			continue
		}
		values = append(values, resolved...)
	}
	if len(values) == 0 {
		return nil, false
	}
	return values, true
}

func resolveMapFieldPathValues(engine read.Engine, typ read.TypeState, ordinal int32, path []string) ([]any, bool) {
	if len(path) == 0 {
		return nil, false
	}
	segment := path[0]
	remaining := path[1:]
	entries := typ.Map.Entries(ordinal)
	if len(entries) == 0 {
		return nil, false
	}
	var targetType string
	selectedOrdinals := make([]int32, 0, len(entries))
	switch segment {
	case "key":
		targetType = typ.Schema.Key
		for _, entry := range entries {
			selectedOrdinals = append(selectedOrdinals, entry.KeyOrdinal)
		}
	case "value":
		targetType = typ.Schema.Value
		for _, entry := range entries {
			selectedOrdinals = append(selectedOrdinals, entry.ValueOrdinal)
		}
	default:
		return nil, false
	}
	if len(remaining) == 0 {
		values := make([]any, len(selectedOrdinals))
		for idx, value := range selectedOrdinals {
			values[idx] = value
		}
		return values, true
	}
	targetState, ok := engine.Type(targetType)
	if !ok {
		return nil, false
	}
	values := make([]any, 0, len(selectedOrdinals))
	for _, selected := range selectedOrdinals {
		resolved, ok := resolveFieldPathValues(engine, targetState, selected, remaining)
		if !ok {
			continue
		}
		values = append(values, resolved...)
	}
	if len(values) == 0 {
		return nil, false
	}
	return values, true
}
