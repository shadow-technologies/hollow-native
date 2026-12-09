package query

import (
	"fmt"
	"strconv"

	"github.com/shadow-technologies/hollow-native/go/index"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

type Match struct {
	Type    string
	Ordinal int32
}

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

func HashSelect(engine read.Engine, typeName, selectPath string, queryPaths []string, values ...any) ([]any, error) {
	idx, err := index.NewHashIndex(engine, typeName, selectPath, queryPaths...)
	if err != nil {
		return nil, err
	}
	return idx.Find(values...), nil
}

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
