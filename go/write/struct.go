package write

import (
	"fmt"
	"reflect"
	"strings"

	"github.com/shadow-technologies/hollow-native/go/schema"
)

func AddStruct(engine *Engine, value any) (int32, error) {
	s, record, err := StructRecord(value)
	if err != nil {
		return -1, err
	}
	if err := engine.AddType(s); err != nil {
		return -1, err
	}
	return engine.Add(s.Name, record)
}

func StructRecord(value any) (schema.Schema, Record, error) {
	v := reflect.ValueOf(value)
	if v.Kind() == reflect.Pointer {
		v = v.Elem()
	}
	if v.Kind() != reflect.Struct {
		return schema.Schema{}, nil, fmt.Errorf("expected struct, got %s", v.Kind())
	}
	t := v.Type()
	typeName := t.Name()
	var fields []schema.Field
	record := Record{}
	var primaryKey []string
	for i := 0; i < t.NumField(); i++ {
		sf := t.Field(i)
		if sf.PkgPath != "" {
			continue
		}
		name, key := hollowFieldName(sf)
		fieldType, ok := hollowFieldType(sf.Type)
		if !ok {
			return schema.Schema{}, nil, fmt.Errorf("unsupported field %s type %s", sf.Name, sf.Type)
		}
		fields = append(fields, schema.Field{Name: name, Type: fieldType})
		record[name] = fieldValue(v.Field(i), fieldType)
		if key {
			primaryKey = append(primaryKey, name)
		}
	}
	s, err := schema.Object(typeName, fields, primaryKey...)
	if err != nil {
		return schema.Schema{}, nil, err
	}
	return s, record, nil
}

func hollowFieldName(field reflect.StructField) (string, bool) {
	tag := field.Tag.Get("hollow")
	if tag == "-" {
		return "", false
	}
	parts := strings.Split(tag, ",")
	name := parts[0]
	if name == "" {
		name = strings.ToLower(field.Name[:1]) + field.Name[1:]
	}
	key := false
	for _, part := range parts[1:] {
		if part == "key" {
			key = true
		}
	}
	return name, key
}

func hollowFieldType(t reflect.Type) (schema.FieldType, bool) {
	switch t.Kind() {
	case reflect.Int, reflect.Int32:
		return schema.Int, true
	case reflect.Int64:
		return schema.Long, true
	case reflect.Bool:
		return schema.Boolean, true
	case reflect.Float32:
		return schema.Float, true
	case reflect.Float64:
		return schema.Double, true
	case reflect.String:
		return schema.String, true
	case reflect.Slice:
		if t.Elem().Kind() == reflect.Uint8 {
			return schema.Bytes, true
		}
	}
	return "", false
}

func fieldValue(v reflect.Value, fieldType schema.FieldType) any {
	switch fieldType {
	case schema.Int:
		return int32(v.Int())
	case schema.Long:
		return v.Int()
	case schema.Boolean:
		return v.Bool()
	case schema.Float:
		return float32(v.Float())
	case schema.Double:
		return v.Float()
	case schema.String:
		return v.String()
	case schema.Bytes:
		return append([]byte(nil), v.Bytes()...)
	default:
		return nil
	}
}
