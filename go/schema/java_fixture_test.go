// SPDX-License-Identifier: Apache-2.0

package schema

import (
	"os"
	"path/filepath"
	"testing"
)

func TestReadJavaGeneratedSchemaFixtures(t *testing.T) {
	tests := map[string]string{
		"Movie.schema.bin":     "Movie @PrimaryKey(id) {\n\tlong id;\n\tstring title;\n\tint rating;\n\tPerson director;\n}",
		"MovieList.schema.bin": "MovieList List<Movie>;",
		"MovieSet.schema.bin":  "MovieSet Set<Movie> @HashKey(id);",
		"MovieMap.schema.bin":  "MovieMap Map<String,Movie> @HashKey(id);",
	}

	for file, want := range tests {
		t.Run(file, func(t *testing.T) {
			f, err := os.Open(filepath.Join("..", "testdata", "java-fixtures", "schemas", file))
			if err != nil {
				t.Fatalf("open Java fixture: %v", err)
			}
			defer f.Close()

			got, err := ReadBinary(f)
			if err != nil {
				t.Fatalf("ReadBinary() error = %v", err)
			}
			if got.String() != want {
				t.Fatalf("ReadBinary() = %q, want %q", got.String(), want)
			}
		})
	}
}
