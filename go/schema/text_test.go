// SPDX-License-Identifier: Apache-2.0

package schema

import "testing"

func TestParseJavaStyleObjectSchema(t *testing.T) {
	text := "Movie @PrimaryKey(id) {\n\tlong id;\n\tstring title;\n\tPerson director;\n}"
	got, err := Parse(text)
	if err != nil {
		t.Fatalf("Parse() error = %v", err)
	}
	if got.String() != text {
		t.Fatalf("Parse().String() = %q, want %q", got.String(), text)
	}
}

func TestParseJavaStyleCollections(t *testing.T) {
	tests := []string{
		"MovieList List<Movie>;",
		"MovieSet Set<Movie> @HashKey(id);",
		"MovieMap Map<String,Movie> @HashKey(id);",
	}
	for _, tt := range tests {
		t.Run(tt, func(t *testing.T) {
			got, err := Parse(tt)
			if err != nil {
				t.Fatalf("Parse() error = %v", err)
			}
			if got.String() != tt {
				t.Fatalf("Parse().String() = %q, want %q", got.String(), tt)
			}
		})
	}
}

func TestParseAllJavaStyleSchemas(t *testing.T) {
	text := "// comment\nMovieList List<Movie>;\n/* block */\nMovieSet Set<Movie> @HashKey(id);"
	got, err := ParseAll(text)
	if err != nil {
		t.Fatalf("ParseAll() error = %v", err)
	}
	if len(got) != 2 {
		t.Fatalf("ParseAll() length = %d, want 2", len(got))
	}
}

func TestParseFieldTypesAreCaseSensitive(t *testing.T) {
	got, err := Parse("Movie { String title; string name; Int count; int n; Bytes b; bytes raw; }")
	if err != nil {
		t.Fatalf("Parse() error = %v", err)
	}
	want := []Field{
		{Name: "title", Type: Reference, ReferencedType: "String"},
		{Name: "name", Type: String},
		{Name: "count", Type: Reference, ReferencedType: "Int"},
		{Name: "n", Type: Int},
		{Name: "b", Type: Reference, ReferencedType: "Bytes"},
		{Name: "raw", Type: Bytes},
	}
	if len(got.Fields) != len(want) {
		t.Fatalf("fields = %+v, want %+v", got.Fields, want)
	}
	for i := range want {
		if got.Fields[i] != want[i] {
			t.Errorf("field %d = %+v, want %+v", i, got.Fields[i], want[i])
		}
	}
}

func TestParseAllSkipsSeparatorsBetweenSchemas(t *testing.T) {
	got, err := ParseAll("Movie @PrimaryKey(id, title.value) { long id; String title; };\nString { string value; }\n;MovieList List<Movie>;")
	if err != nil {
		t.Fatalf("ParseAll() error = %v", err)
	}
	if len(got) != 3 {
		t.Fatalf("ParseAll() = %d schemas, want 3", len(got))
	}
	if pk := got[0].PrimaryKey; len(pk) != 2 || pk[1] != "title.value" {
		t.Fatalf("primary key = %v", pk)
	}
}
