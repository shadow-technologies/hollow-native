package history

import (
	"fmt"
	"reflect"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

type TypeChange struct {
	Type     string
	Added    []int32
	Removed  []int32
	Modified []int32
}

func DiffObjects(before, after read.Engine, typeName string) (TypeChange, error) {
	beforeType, beforeOK := before.Type(typeName)
	afterType, afterOK := after.Type(typeName)
	if !beforeOK || beforeType.Object == nil {
		return TypeChange{}, fmt.Errorf("before object type %s not found", typeName)
	}
	if !afterOK || afterType.Object == nil {
		return TypeChange{}, fmt.Errorf("after object type %s not found", typeName)
	}
	change := TypeChange{Type: typeName}
	maxOrdinal := max(int(beforeType.Object.MaxOrdinal), int(afterType.Object.MaxOrdinal))
	for ordinal := 0; ordinal <= maxOrdinal; ordinal++ {
		beforePresent := beforeType.Object.IsPopulated(int32(ordinal))
		afterPresent := afterType.Object.IsPopulated(int32(ordinal))
		switch {
		case !beforePresent && afterPresent:
			change.Added = append(change.Added, int32(ordinal))
		case beforePresent && !afterPresent:
			change.Removed = append(change.Removed, int32(ordinal))
		case beforePresent && afterPresent:
			beforeRecord := objectRecord(beforeType, int32(ordinal))
			afterRecord := objectRecord(afterType, int32(ordinal))
			if !reflect.DeepEqual(beforeRecord, afterRecord) {
				change.Modified = append(change.Modified, int32(ordinal))
			}
		}
	}
	return change, nil
}

func objectRecord(typ read.TypeState, ordinal int32) map[string]any {
	record := make(map[string]any, len(typ.Schema.Fields))
	for _, field := range typ.Schema.Fields {
		switch field.Type {
		case schema.Reference:
			if value, ok := typ.Object.ReadOrdinal(ordinal, field.Name); ok {
				record[field.Name] = value
			}
		case schema.Int:
			if value, ok := typ.Object.ReadInt(ordinal, field.Name); ok {
				record[field.Name] = value
			}
		case schema.Long:
			if value, ok := typ.Object.ReadLong(ordinal, field.Name); ok {
				record[field.Name] = value
			}
		case schema.Boolean:
			if value, ok := typ.Object.ReadBool(ordinal, field.Name); ok {
				record[field.Name] = value
			}
		case schema.Float:
			if value, ok := typ.Object.ReadFloat(ordinal, field.Name); ok {
				record[field.Name] = value
			}
		case schema.Double:
			if value, ok := typ.Object.ReadDouble(ordinal, field.Name); ok {
				record[field.Name] = value
			}
		case schema.String:
			if value, ok := typ.Object.ReadString(ordinal, field.Name); ok {
				record[field.Name] = value
			}
		case schema.Bytes:
			if value, ok := typ.Object.ReadBytes(ordinal, field.Name); ok {
				record[field.Name] = value
			}
		}
	}
	return record
}
