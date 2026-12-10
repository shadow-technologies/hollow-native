// SPDX-License-Identifier: Apache-2.0

package schema

import (
	"bytes"
	"encoding/hex"
	"testing"
)

func TestObjectSchemaBinaryMatchesJavaLayout(t *testing.T) {
	s, err := Object("Movie", []Field{
		{Name: "id", Type: Long},
		{Name: "title", Type: String},
		{Name: "rating", Type: Int},
		{Name: "director", Type: Reference, ReferencedType: "Person"},
	}, "id")
	if err != nil {
		t.Fatalf("Object() error = %v", err)
	}

	var buf bytes.Buffer
	if err := WriteBinary(&buf, s); err != nil {
		t.Fatalf("WriteBinary() error = %v", err)
	}

	const wantHex = "0600054d6f766965010002696400040002696400044c4f4e4700057469746c650006535452494e470006726174696e670003494e5400086469726563746f7200095245464552454e43450006506572736f6e"
	if got := hex.EncodeToString(buf.Bytes()); got != wantHex {
		t.Fatalf("WriteBinary() = %s, want %s", got, wantHex)
	}

	got, err := ReadBinary(bytes.NewReader(buf.Bytes()))
	if err != nil {
		t.Fatalf("ReadBinary() error = %v", err)
	}
	if got.String() != s.String() {
		t.Fatalf("ReadBinary() = %q, want %q", got.String(), s.String())
	}
}

func TestCollectionSchemasRoundTrip(t *testing.T) {
	tests := []Schema{
		must(List("MovieList", "Movie")),
		must(Set("MovieSet", "Movie", "id")),
		must(Map("MovieMap", "String", "Movie", "id")),
	}

	for _, tt := range tests {
		t.Run(tt.Name, func(t *testing.T) {
			var buf bytes.Buffer
			if err := WriteBinary(&buf, tt); err != nil {
				t.Fatalf("WriteBinary() error = %v", err)
			}
			got, err := ReadBinary(bytes.NewReader(buf.Bytes()))
			if err != nil {
				t.Fatalf("ReadBinary() error = %v", err)
			}
			if got.String() != tt.String() {
				t.Fatalf("ReadBinary() = %q, want %q", got.String(), tt.String())
			}
		})
	}
}

func TestObjectSchemaStringMatchesJavaStyle(t *testing.T) {
	s := must(Object("Movie", []Field{
		{Name: "id", Type: Long},
		{Name: "title", Type: String},
		{Name: "director", Type: Reference, ReferencedType: "Person"},
	}, "id"))
	const want = "Movie @PrimaryKey(id) {\n\tlong id;\n\tstring title;\n\tPerson director;\n}"
	if got := s.String(); got != want {
		t.Fatalf("String() = %q, want %q", got, want)
	}
}

func must(s Schema, err error) Schema {
	if err != nil {
		panic(err)
	}
	return s
}
