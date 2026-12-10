// SPDX-License-Identifier: Apache-2.0

package stringifier

import (
	"encoding/json"
	"fmt"
	"sort"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// ObjectJSON renders the record at ordinal of the object type typeName, with
// the records it references, as a JSON object. Each object carries its type
// and ordinal in the members "_type" and "_ordinal" and a member per field;
// a list or set is an array, a map an array of {"key": ..., "value": ...}
// objects, and null is null. It returns an error if engine has no object
// type typeName, and json.Marshal's error for a value JSON cannot hold (a
// NaN or infinite FLOAT or DOUBLE).
func ObjectJSON(engine read.Engine, typeName string, ordinal int32) (string, error) {
	typ, ok := engine.Type(typeName)
	if !ok || typ.Object == nil {
		return "", fmt.Errorf("object type %s not found", typeName)
	}
	data := objectJSON(engine, typ, ordinal)
	out, err := json.Marshal(data)
	if err != nil {
		return "", err
	}
	return string(out), nil
}

func objectJSON(engine read.Engine, typ read.TypeState, ordinal int32) map[string]any {
	out := map[string]any{"_type": typ.Schema.Name, "_ordinal": ordinal}
	for _, field := range typ.Schema.Fields {
		out[field.Name] = fieldJSON(engine, typ.Object, ordinal, field)
	}
	return out
}

func fieldJSON(engine read.Engine, obj *read.ObjectState, ordinal int32, field schema.Field) any {
	switch field.Type {
	case schema.Reference:
		ref, ok := obj.ReadOrdinal(ordinal, field.Name)
		if !ok {
			return nil
		}
		refType, ok := engine.Type(field.ReferencedType)
		if !ok {
			return map[string]any{"_type": field.ReferencedType, "_ordinal": ref}
		}
		return refJSON(engine, refType, ref)
	case schema.Int:
		v, ok := obj.ReadInt(ordinal, field.Name)
		if !ok {
			return nil
		}
		return v
	case schema.Long:
		v, ok := obj.ReadLong(ordinal, field.Name)
		if !ok {
			return nil
		}
		return v
	case schema.Boolean:
		v, ok := obj.ReadBool(ordinal, field.Name)
		if !ok {
			return nil
		}
		return v
	case schema.Float:
		v, ok := obj.ReadFloat(ordinal, field.Name)
		if !ok {
			return nil
		}
		return v
	case schema.Double:
		v, ok := obj.ReadDouble(ordinal, field.Name)
		if !ok {
			return nil
		}
		return v
	case schema.String:
		v, ok := obj.ReadString(ordinal, field.Name)
		if !ok {
			return nil
		}
		return v
	case schema.Bytes:
		v, ok := obj.ReadBytes(ordinal, field.Name)
		if !ok {
			return nil
		}
		// An array of the signed byte values, as Java's
		// HollowRecordJsonStringifier writes (Arrays.toString); a []byte
		// would marshal as base64.
		signed := make([]int8, len(v))
		for i, c := range v {
			signed[i] = int8(c)
		}
		return signed
	default:
		return nil
	}
}

func refJSON(engine read.Engine, typ read.TypeState, ordinal int32) any {
	switch {
	case typ.Object != nil:
		return objectJSON(engine, typ, ordinal)
	case typ.List != nil:
		values := []any{}
		for _, element := range typ.List.Elements(ordinal) {
			if child, ok := engine.Type(typ.Schema.Element); ok {
				values = append(values, refJSON(engine, child, element))
			}
		}
		return values
	case typ.Set != nil:
		values := []any{}
		for _, element := range typ.Set.Elements(ordinal) {
			if child, ok := engine.Type(typ.Schema.Element); ok {
				values = append(values, refJSON(engine, child, element))
			}
		}
		sort.Slice(values, func(i, j int) bool { return fmt.Sprint(values[i]) < fmt.Sprint(values[j]) })
		return values
	case typ.Map != nil:
		values := []any{}
		for _, entry := range typ.Map.Entries(ordinal) {
			item := map[string]any{}
			if keyType, ok := engine.Type(typ.Schema.Key); ok {
				item["key"] = refJSON(engine, keyType, entry.KeyOrdinal)
			}
			if valueType, ok := engine.Type(typ.Schema.Value); ok {
				item["value"] = refJSON(engine, valueType, entry.ValueOrdinal)
			}
			values = append(values, item)
		}
		sort.Slice(values, func(i, j int) bool { return fmt.Sprint(values[i]) < fmt.Sprint(values[j]) })
		return values
	default:
		return map[string]any{"_type": typ.Schema.Name, "_ordinal": ordinal}
	}
}
