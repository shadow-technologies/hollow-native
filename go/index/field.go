// SPDX-License-Identifier: Apache-2.0

package index

import (
	"strings"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// ResolveFieldPath returns the value a dotted field path reaches from the
// record at ordinal of typ, when it reaches exactly one. Paths follow
// references and traverse collections ("element", "key", "value"); a path
// that ends at a reference yields the referenced ordinal.
func ResolveFieldPath(engine read.Engine, typ read.TypeState, ordinal int32, fieldPath string) (any, bool) {
	values, ok := ResolveFieldPathAll(engine, typ, ordinal, fieldPath)
	if !ok || len(values) != 1 {
		return nil, false
	}
	return values[0], true
}

// ResolveFieldPathAll returns every value a dotted field path reaches from
// the record at ordinal of typ, as ResolveFieldPath does.
func ResolveFieldPathAll(engine read.Engine, typ read.TypeState, ordinal int32, fieldPath string) ([]any, bool) {
	return resolveFieldPathValues(engine, typ, ordinal, strings.Split(fieldPath, "."))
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
