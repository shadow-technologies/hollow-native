package schema

import "fmt"

func CommonObject(a, b Schema) (Schema, error) {
	if a.Kind != ObjectKind || b.Kind != ObjectKind {
		return Schema{}, fmt.Errorf("common schema requires object schemas")
	}
	if a.Name != b.Name {
		return Schema{}, fmt.Errorf("cannot find common schema for different types %s and %s", a.Name, b.Name)
	}

	other := make(map[string]Field, len(b.Fields))
	for _, f := range b.Fields {
		other[f.Name] = f
	}

	fields := make([]Field, 0)
	for _, f := range a.Fields {
		if bf, ok := other[f.Name]; ok {
			if !sameFieldType(f, bf) {
				return Schema{}, fmt.Errorf("incompatible field %s.%s: %s vs %s", a.Name, f.Name, fieldTypeDescription(f), fieldTypeDescription(bf))
			}
			fields = append(fields, f)
		}
	}

	var pk []string
	if equalStrings(a.PrimaryKey, b.PrimaryKey) {
		pk = a.PrimaryKey
	}
	return Object(a.Name, fields, pk...)
}

func UnionObject(a, b Schema) (Schema, error) {
	if a.Kind != ObjectKind || b.Kind != ObjectKind {
		return Schema{}, fmt.Errorf("union schema requires object schemas")
	}
	if a.Name != b.Name {
		return Schema{}, fmt.Errorf("cannot find union schema for different types %s and %s", a.Name, b.Name)
	}

	fields := append([]Field(nil), a.Fields...)
	seen := make(map[string]Field, len(fields))
	for _, f := range fields {
		seen[f.Name] = f
	}
	for _, f := range b.Fields {
		if existing, ok := seen[f.Name]; ok {
			if !sameFieldType(existing, f) {
				return Schema{}, fmt.Errorf("incompatible field %s.%s: %s vs %s", a.Name, f.Name, fieldTypeDescription(existing), fieldTypeDescription(f))
			}
			continue
		}
		fields = append(fields, f)
	}

	var pk []string
	if equalStrings(a.PrimaryKey, b.PrimaryKey) {
		pk = a.PrimaryKey
	}
	return Object(a.Name, fields, pk...)
}

func sameFieldType(a, b Field) bool {
	return a.Type == b.Type && a.ReferencedType == b.ReferencedType
}

func fieldTypeDescription(f Field) string {
	if f.Type == Reference {
		return f.ReferencedType
	}
	return string(f.Type)
}

func equalStrings(a, b []string) bool {
	if len(a) != len(b) {
		return false
	}
	for i := range a {
		if a[i] != b[i] {
			return false
		}
	}
	return true
}
