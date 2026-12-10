// SPDX-License-Identifier: Apache-2.0

package query

import (
	"fmt"
	"strconv"
	"strings"

	"github.com/shadow-technologies/hollow-native/go/index"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// Match is a record a query found: its type and its ordinal in the state
// queried.
type Match struct {
	Type    string // the record's object type
	Ordinal int32  // the record's ordinal in the state queried
}

// FieldEquals returns the records of object type typeName whose value at
// fieldPath (see index.ResolveFieldPath: dots follow references) equals
// value, compared by their fmt.Sprint renderings, in ascending ordinal
// order. It scans every record; build an index for repeated lookups. It
// returns an error if engine has no object type typeName; a record the path
// does not reach exactly one value from does not match.
func FieldEquals(engine read.Engine, typeName, fieldPath string, value any) ([]Match, error) {
	typ, ok := engine.Type(typeName)
	if !ok || typ.Object == nil {
		return nil, fmt.Errorf("object type %s not found", typeName)
	}
	matches := []Match{}
	for ordinal := int32(0); ordinal <= typ.Object.MaxOrdinal; ordinal++ {
		if !typ.Object.IsPopulated(ordinal) {
			continue
		}
		got, ok := index.ResolveFieldPath(engine, typ, ordinal, fieldPath)
		if ok && fmt.Sprint(got) == fmt.Sprint(value) {
			matches = append(matches, Match{Type: typeName, Ordinal: ordinal})
		}
	}
	return matches, nil
}

// Unique finds the record of typeName whose keyFields equal values, as
// index.UniqueKey.Find does, building the index for this one lookup. It
// reports false when no record matches, and returns the error of
// index.NewUniqueKey when the index cannot be built.
func Unique(engine read.Engine, typeName string, keyFields []string, values ...any) (Match, bool, error) {
	idx, err := index.NewUniqueKey(engine, typeName, keyFields...)
	if err != nil {
		return Match{}, false, err
	}
	ordinal, ok := idx.Find(values...)
	if !ok {
		return Match{}, false, nil
	}
	return Match{Type: typeName, Ordinal: ordinal}, true, nil
}

// HashSelect finds the records of typeName whose queryPaths equal values
// and returns what selectPath reaches from each: the selected ordinals (as
// int32 values), or, when selectPath ends at a value field, that field's
// values. It returns the error of index.NewHashIndex when the index cannot
// be built.
func HashSelect(engine read.Engine, typeName, selectPath string, queryPaths []string, values ...any) ([]any, error) {
	idx, err := index.NewHashIndex(engine, typeName, selectPath, queryPaths...)
	if err != nil {
		return nil, err
	}
	holder, field, ok := valueFieldOf(engine, typeName, selectPath)
	if !ok {
		return idx.Find(values...), nil
	}
	var out []any
	for ordinal := range idx.FindMatches(values...).All() {
		if v, ok := index.ResolveFieldPath(engine, holder, ordinal, field); ok {
			out = append(out, v)
		}
	}
	return out, nil
}

// valueFieldOf reports whether a select path ends at a value (non-reference)
// field, and returns the type holding it and the field's name.
func valueFieldOf(engine read.Engine, typeName, path string) (read.TypeState, string, bool) {
	if path == "" {
		return read.TypeState{}, "", false
	}
	parts := strings.Split(path, ".")
	for i, part := range parts {
		typ, ok := engine.Type(typeName)
		if !ok {
			return read.TypeState{}, "", false
		}
		s := typ.Schema
		switch s.Kind {
		case schema.ObjectKind:
			var field *schema.Field
			for n := range s.Fields {
				if s.Fields[n].Name == part {
					field = &s.Fields[n]
				}
			}
			if field == nil {
				return read.TypeState{}, "", false
			}
			if field.Type != schema.Reference {
				return typ, part, i == len(parts)-1
			}
			typeName = field.ReferencedType
		case schema.ListKind, schema.SetKind:
			typeName = s.Element
		default:
			if part == "key" {
				typeName = s.Key
			} else {
				typeName = s.Value
			}
		}
	}
	return read.TypeState{}, "", false
}

// PrimaryKey finds the record of typeName with the given primary key
// values (the key its schema declares), building the index for this one
// lookup. It reports false when no record matches, and returns the error of
// index.NewPrimaryKey when the index cannot be built.
func PrimaryKey(engine read.Engine, typeName string, values ...any) (Match, bool, error) {
	idx, err := index.NewPrimaryKey(engine, typeName)
	if err != nil {
		return Match{}, false, err
	}
	ordinal, ok := idx.Find(values...)
	if !ok {
		return Match{}, false, nil
	}
	return Match{Type: typeName, Ordinal: ordinal}, true, nil
}

// FieldMatchByType returns the records of object type typeName whose field
// fieldName equals fieldValue, given as text and parsed as the field's type
// (a value that does not parse matches nothing; bytes compare as their
// string). A reference field matches through the referenced record when its
// type has a single field (as String does), and otherwise by the referenced
// ordinal. A type without the field has no matches. It is Java's
// HollowFieldMatchQuery for one type. It returns an error if engine has no
// object type typeName.
func FieldMatchByType(engine read.Engine, typeName, fieldName, fieldValue string) ([]Match, error) {
	typ, ok := engine.Type(typeName)
	if !ok || typ.Object == nil {
		return nil, fmt.Errorf("object type %s not found", typeName)
	}
	fieldIndex := typ.Object.FieldIndex(fieldName)
	if fieldIndex < 0 {
		return nil, nil
	}
	fieldSchema := typ.Schema.Fields[fieldIndex]
	matches := make([]Match, 0, maxInt32(0, typ.Object.MaxOrdinal+1))
	for ordinal := int32(0); ordinal <= typ.Object.MaxOrdinal; ordinal++ {
		if !typ.Object.IsPopulated(ordinal) {
			continue
		}
		matched, err := objectFieldMatches(engine, typ, ordinal, fieldSchema, fieldValue)
		if err != nil {
			return nil, err
		}
		if matched {
			matches = append(matches, Match{Type: typeName, Ordinal: ordinal})
		}
	}
	return matches, nil
}

// FieldMatchAll is FieldMatchByType over every object type that has a field
// named fieldName (Java's HollowFieldMatchQuery.findMatchingRecords).
func FieldMatchAll(engine read.Engine, fieldName, fieldValue string) ([]Match, error) {
	matches := []Match{}
	for _, typ := range engine.Types {
		if typ.Object == nil {
			continue
		}
		typeMatches, err := FieldMatchByType(engine, typ.Schema.Name, fieldName, fieldValue)
		if err != nil {
			return nil, err
		}
		matches = append(matches, typeMatches...)
	}
	return matches, nil
}

func objectFieldMatches(engine read.Engine, typ read.TypeState, ordinal int32, field schema.Field, fieldValue string) (bool, error) {
	switch field.Type {
	case schema.Int:
		want, err := strconv.ParseInt(fieldValue, 10, 32)
		if err != nil {
			return false, nil
		}
		got, ok := typ.Object.ReadInt(ordinal, field.Name)
		return ok && got == int32(want), nil
	case schema.Long:
		want, err := strconv.ParseInt(fieldValue, 10, 64)
		if err != nil {
			return false, nil
		}
		got, ok := typ.Object.ReadLong(ordinal, field.Name)
		return ok && got == want, nil
	case schema.Boolean:
		want, err := strconv.ParseBool(fieldValue)
		if err != nil {
			return false, nil
		}
		got, ok := typ.Object.ReadBool(ordinal, field.Name)
		return ok && got == want, nil
	case schema.Float:
		want, err := strconv.ParseFloat(fieldValue, 32)
		if err != nil {
			return false, nil
		}
		got, ok := typ.Object.ReadFloat(ordinal, field.Name)
		return ok && got == float32(want), nil
	case schema.Double:
		want, err := strconv.ParseFloat(fieldValue, 64)
		if err != nil {
			return false, nil
		}
		got, ok := typ.Object.ReadDouble(ordinal, field.Name)
		return ok && got == want, nil
	case schema.String:
		got, ok := typ.Object.ReadString(ordinal, field.Name)
		return ok && got == fieldValue, nil
	case schema.Bytes:
		got, ok := typ.Object.ReadBytes(ordinal, field.Name)
		return ok && string(got) == fieldValue, nil
	case schema.Reference:
		refOrdinal, ok := typ.Object.ReadOrdinal(ordinal, field.Name)
		if !ok {
			return false, nil
		}
		referencedType, ok := engine.Type(field.ReferencedType)
		if !ok || referencedType.Object == nil {
			return false, nil
		}
		if len(referencedType.Schema.Fields) == 1 {
			return objectFieldMatches(engine, referencedType, refOrdinal, referencedType.Schema.Fields[0], fieldValue)
		}
		want, err := strconv.ParseInt(fieldValue, 10, 32)
		if err != nil {
			return false, nil
		}
		return refOrdinal == int32(want), nil
	default:
		return false, nil
	}
}

func maxInt32(a, b int32) int {
	if a > b {
		return int(a)
	}
	return int(b)
}
