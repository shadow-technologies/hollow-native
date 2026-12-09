package index

import (
	"fmt"
	"math"
	"strconv"
	"strings"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

const keySeparator = "\x00"

type scalarKeyKind uint8

const (
	scalarKeyNone scalarKeyKind = iota
	scalarKeyInt
	scalarKeyLong
	scalarKeyRef
	scalarKeyString
	scalarKeyBool
	scalarKeyFloat
	scalarKeyDouble
)

func splitPath(path string) []string {
	if strings.IndexByte(path, '.') < 0 {
		return []string{path}
	}
	return strings.Split(path, ".")
}

func keyPart(value any) string {
	switch v := value.(type) {
	case string:
		return v
	case int:
		return strconv.Itoa(v)
	case int8:
		return strconv.FormatInt(int64(v), 10)
	case int16:
		return strconv.FormatInt(int64(v), 10)
	case int32:
		return strconv.FormatInt(int64(v), 10)
	case int64:
		return strconv.FormatInt(v, 10)
	case uint:
		return strconv.FormatUint(uint64(v), 10)
	case uint8:
		return strconv.FormatUint(uint64(v), 10)
	case uint16:
		return strconv.FormatUint(uint64(v), 10)
	case uint32:
		return strconv.FormatUint(uint64(v), 10)
	case uint64:
		return strconv.FormatUint(v, 10)
	case uintptr:
		return strconv.FormatUint(uint64(v), 10)
	case bool:
		if v {
			return "true"
		}
		return "false"
	case float32:
		return strconv.FormatFloat(float64(v), 'g', -1, 32)
	case float64:
		return strconv.FormatFloat(v, 'g', -1, 64)
	case []byte:
		return string(v)
	case fmt.Stringer:
		return v.String()
	default:
		return fmt.Sprint(value)
	}
}

func keyFromParts(parts []string) string {
	if len(parts) == 0 {
		return ""
	}
	if len(parts) == 1 {
		return parts[0]
	}
	return strings.Join(parts, keySeparator)
}

func keyFromValues(values []any) string {
	if len(values) == 0 {
		return ""
	}
	if len(values) == 1 {
		return keyPart(values[0])
	}
	parts := make([]string, len(values))
	for idx, value := range values {
		parts[idx] = keyPart(value)
	}
	return keyFromParts(parts)
}

func scalarKeyKindForPath(typ read.TypeState, path string) (scalarKeyKind, string, int, bool) {
	if typ.Object == nil || strings.IndexByte(path, '.') >= 0 {
		return scalarKeyNone, "", -1, false
	}
	fieldIdx := typ.Object.FieldIndex(path)
	if fieldIdx < 0 {
		return scalarKeyNone, "", -1, false
	}
	switch typ.Object.Schema.Fields[fieldIdx].Type {
	case schema.Int:
		return scalarKeyInt, path, fieldIdx, true
	case schema.Long:
		return scalarKeyLong, path, fieldIdx, true
	case schema.Reference:
		return scalarKeyRef, path, fieldIdx, true
	case schema.String:
		return scalarKeyString, path, fieldIdx, true
	case schema.Boolean:
		return scalarKeyBool, path, fieldIdx, true
	case schema.Float:
		return scalarKeyFloat, path, fieldIdx, true
	case schema.Double:
		return scalarKeyDouble, path, fieldIdx, true
	default:
		return scalarKeyNone, "", -1, false
	}
}

func intFieldModeForScalar(kind scalarKeyKind) (read.IntFieldMode, bool) {
	switch kind {
	case scalarKeyInt:
		return read.IntFieldModeInt, true
	case scalarKeyLong:
		return read.IntFieldModeLong, true
	case scalarKeyRef:
		return read.IntFieldModeRef, true
	default:
		return 0, false
	}
}

func scalarIntObjectValue(state *read.ObjectState, ordinal int32, fieldName string, kind scalarKeyKind) (int64, bool) {
	fieldIdx := state.FieldIndex(fieldName)
	if fieldIdx < 0 {
		return 0, false
	}
	return scalarIntObjectValueByIndex(state, ordinal, fieldIdx, kind)
}

func scalarIntObjectValueByIndex(state *read.ObjectState, ordinal int32, fieldIdx int, kind scalarKeyKind) (int64, bool) {
	switch kind {
	case scalarKeyInt:
		value, ok := state.ReadIntByIndex(ordinal, fieldIdx)
		if !ok {
			return 0, false
		}
		return int64(value), true
	case scalarKeyLong:
		value, ok := state.ReadLongByIndex(ordinal, fieldIdx)
		if !ok {
			return 0, false
		}
		return value, true
	case scalarKeyRef:
		value, ok := state.ReadOrdinalByIndex(ordinal, fieldIdx)
		if !ok {
			return 0, false
		}
		return int64(value), true
	default:
		return 0, false
	}
}

func scalarStringObjectValue(state *read.ObjectState, ordinal int32, fieldName string) (string, bool) {
	fieldIdx := state.FieldIndex(fieldName)
	if fieldIdx < 0 {
		return "", false
	}
	return scalarStringObjectValueByIndex(state, ordinal, fieldIdx)
}

func scalarStringObjectValueByIndex(state *read.ObjectState, ordinal int32, fieldIdx int) (string, bool) {
	value, ok := state.ReadStringByIndex(ordinal, fieldIdx)
	if !ok {
		return "", false
	}
	return value, true
}

func scalarBoolObjectValue(state *read.ObjectState, ordinal int32, fieldName string) (bool, bool) {
	fieldIdx := state.FieldIndex(fieldName)
	if fieldIdx < 0 {
		return false, false
	}
	return scalarBoolObjectValueByIndex(state, ordinal, fieldIdx)
}

func scalarBoolObjectValueByIndex(state *read.ObjectState, ordinal int32, fieldIdx int) (bool, bool) {
	value, ok := state.ReadBoolByIndex(ordinal, fieldIdx)
	if !ok {
		return false, false
	}
	return value, true
}

func scalarFloatObjectValue(state *read.ObjectState, ordinal int32, fieldName string) (uint32, bool) {
	fieldIdx := state.FieldIndex(fieldName)
	if fieldIdx < 0 {
		return 0, false
	}
	return scalarFloatObjectValueByIndex(state, ordinal, fieldIdx)
}

func scalarFloatObjectValueByIndex(state *read.ObjectState, ordinal int32, fieldIdx int) (uint32, bool) {
	value, ok := state.ReadFloatByIndex(ordinal, fieldIdx)
	if !ok {
		return 0, false
	}
	return math.Float32bits(value), true
}

func scalarDoubleObjectValue(state *read.ObjectState, ordinal int32, fieldName string) (uint64, bool) {
	fieldIdx := state.FieldIndex(fieldName)
	if fieldIdx < 0 {
		return 0, false
	}
	return scalarDoubleObjectValueByIndex(state, ordinal, fieldIdx)
}

func scalarDoubleObjectValueByIndex(state *read.ObjectState, ordinal int32, fieldIdx int) (uint64, bool) {
	value, ok := state.ReadDoubleByIndex(ordinal, fieldIdx)
	if !ok {
		return 0, false
	}
	return math.Float64bits(value), true
}

func scalarStringLookupValue(value any) (string, bool) {
	text, ok := value.(string)
	if !ok {
		return "", false
	}
	return text, true
}

func scalarBoolLookupValue(value any) (bool, bool) {
	boolean, ok := value.(bool)
	if !ok {
		return false, false
	}
	return boolean, true
}

func scalarFloatLookupValue(value any) (uint32, bool) {
	switch v := value.(type) {
	case float32:
		return math.Float32bits(v), true
	case float64:
		return math.Float32bits(float32(v)), true
	default:
		return 0, false
	}
}

func scalarDoubleLookupValue(value any) (uint64, bool) {
	switch v := value.(type) {
	case float32:
		return math.Float64bits(float64(v)), true
	case float64:
		return math.Float64bits(v), true
	default:
		return 0, false
	}
}

func scalarKeyFromObject(state *read.ObjectState, ordinal int32, fieldName string, kind scalarKeyKind) (any, bool) {
	switch kind {
	case scalarKeyInt, scalarKeyLong, scalarKeyRef:
		value, ok := scalarIntObjectValue(state, ordinal, fieldName, kind)
		if !ok {
			return nil, false
		}
		return value, true
	case scalarKeyString:
		value, ok := scalarStringObjectValue(state, ordinal, fieldName)
		if !ok {
			return nil, false
		}
		return value, true
	case scalarKeyBool:
		value, ok := scalarBoolObjectValue(state, ordinal, fieldName)
		if !ok {
			return nil, false
		}
		return value, true
	case scalarKeyFloat:
		value, ok := scalarFloatObjectValue(state, ordinal, fieldName)
		if !ok {
			return nil, false
		}
		return value, true
	case scalarKeyDouble:
		value, ok := scalarDoubleObjectValue(state, ordinal, fieldName)
		if !ok {
			return nil, false
		}
		return value, true
	default:
		return nil, false
	}
}

func scalarKeyFromLookup(value any, kind scalarKeyKind) (any, bool) {
	switch kind {
	case scalarKeyInt, scalarKeyLong, scalarKeyRef:
		intValue, ok := scalarIntLookupValue(value)
		if !ok {
			return nil, false
		}
		return intValue, true
	case scalarKeyString:
		text, ok := scalarStringLookupValue(value)
		if !ok {
			return nil, false
		}
		return text, true
	case scalarKeyBool:
		boolean, ok := scalarBoolLookupValue(value)
		if !ok {
			return nil, false
		}
		return boolean, true
	case scalarKeyFloat:
		floatValue, ok := scalarFloatLookupValue(value)
		if !ok {
			return nil, false
		}
		return floatValue, true
	case scalarKeyDouble:
		doubleValue, ok := scalarDoubleLookupValue(value)
		if !ok {
			return nil, false
		}
		return doubleValue, true
	default:
		return nil, false
	}
}

func scalarIntLookupValue(value any) (int64, bool) {
	switch v := value.(type) {
	case int:
		return int64(v), true
	case int8:
		return int64(v), true
	case int16:
		return int64(v), true
	case int32:
		return int64(v), true
	case int64:
		return v, true
	case uint:
		if uint64(v) > math.MaxInt64 {
			return 0, false
		}
		return int64(v), true
	case uint8:
		return int64(v), true
	case uint16:
		return int64(v), true
	case uint32:
		return int64(v), true
	case uint64:
		if v > math.MaxInt64 {
			return 0, false
		}
		return int64(v), true
	case uintptr:
		if uint64(v) > math.MaxInt64 {
			return 0, false
		}
		return int64(v), true
	default:
		return 0, false
	}
}

func scalarIntLookupValueFast(value any) (int64, bool) {
	if v, ok := value.(int32); ok {
		return int64(v), true
	}
	return scalarIntLookupValue(value)
}

func forEachObjectOrdinal(state *read.ObjectState, fn func(ordinal int32)) {
	if state == nil {
		return
	}
	for ordinal := int32(0); ordinal <= state.MaxOrdinal; ordinal++ {
		if !isPopulatedOrdinal(state.Populated, ordinal) {
			continue
		}
		fn(ordinal)
	}
}

func isPopulatedOrdinal(populated []uint64, ordinal int32) bool {
	if ordinal < 0 {
		return false
	}
	idx := int(ordinal / 64)
	if idx < 0 || idx >= len(populated) {
		return false
	}
	bit := uint(ordinal % 64)
	return populated[idx]&(uint64(1)<<bit) != 0
}
