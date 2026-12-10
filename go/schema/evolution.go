// SPDX-License-Identifier: Apache-2.0

package schema

import "fmt"

// CommonObject returns the object schema of the fields a and b have in
// common, in a's order (Java's HollowObjectSchema.findCommonSchema). Its
// primary key is a's if b has the same one, and empty otherwise. It returns
// an error if a or b is not an object schema, if their names differ, or if a
// field they share has different types in each.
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

// UnionObject returns the object schema with a's fields followed by the
// fields only b has (Java's HollowObjectSchema.findUnionSchema). Its primary
// key is a's if b has the same one, and empty otherwise. It returns an error
// in the cases [CommonObject] does.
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
