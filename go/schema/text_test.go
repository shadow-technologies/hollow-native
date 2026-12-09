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
