// SPDX-License-Identifier: Apache-2.0

package schema

import "testing"

func TestCommonObjectMatchesJavaFieldIntersection(t *testing.T) {
	a := must(Object("Movie", []Field{
		{Name: "id", Type: Long},
		{Name: "title", Type: String},
		{Name: "director", Type: Reference, ReferencedType: "Person"},
	}, "id"))
	b := must(Object("Movie", []Field{
		{Name: "id", Type: Long},
		{Name: "rating", Type: Int},
		{Name: "director", Type: Reference, ReferencedType: "Person"},
	}, "id"))

	got, err := CommonObject(a, b)
	if err != nil {
		t.Fatalf("CommonObject() error = %v", err)
	}
	const want = "Movie @PrimaryKey(id) {\n\tlong id;\n\tPerson director;\n}"
	if got.String() != want {
		t.Fatalf("CommonObject() = %q, want %q", got.String(), want)
	}
}

func TestUnionObjectMatchesJavaFieldAppendOrder(t *testing.T) {
	a := must(Object("Movie", []Field{{Name: "id", Type: Long}, {Name: "title", Type: String}}, "id"))
	b := must(Object("Movie", []Field{{Name: "id", Type: Long}, {Name: "rating", Type: Int}}, "id"))

	got, err := UnionObject(a, b)
	if err != nil {
		t.Fatalf("UnionObject() error = %v", err)
	}
	const want = "Movie @PrimaryKey(id) {\n\tlong id;\n\tstring title;\n\tint rating;\n}"
	if got.String() != want {
		t.Fatalf("UnionObject() = %q, want %q", got.String(), want)
	}
}

func TestCommonObjectRejectsIncompatibleFieldTypes(t *testing.T) {
	a := must(Object("Movie", []Field{{Name: "id", Type: Long}}))
	b := must(Object("Movie", []Field{{Name: "id", Type: String}}))
	if _, err := CommonObject(a, b); err == nil {
		t.Fatalf("CommonObject() error = nil, want incompatible field error")
	}
}
