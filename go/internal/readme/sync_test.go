// SPDX-License-Identifier: Apache-2.0

package readme_test

import (
	"bytes"
	"os"
	"regexp"
	"strings"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/codegen"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

var fence = regexp.MustCompile("(?s)```(\\w*)\\n(.*?)```")

// normalize drops blank lines and the indentation of the others.
func normalize(text string) string {
	var lines []string
	for _, l := range strings.Split(text, "\n") {
		if l = strings.TrimSpace(l); l != "" {
			lines = append(lines, l)
		}
	}
	return strings.Join(lines, "\n")
}

func readFile(t *testing.T, path string) string {
	t.Helper()
	data, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	return string(data)
}

// TestReadmeSnippetsAreTested checks that every Go snippet of the README is
// part of the walkthrough test, so that the README compiles and runs.
// Snippets that are only comments (a go:generate line) are skipped.
func TestReadmeSnippetsAreTested(t *testing.T) {
	readme := readFile(t, "../../README.md")
	tested := normalize(readFile(t, "readme_test.go"))
	n := 0
	for _, m := range fence.FindAllStringSubmatch(readme, -1) {
		if m[1] != "go" {
			continue
		}
		snippet := normalize(m[2])
		code := false
		for _, l := range strings.Split(snippet, "\n") {
			code = code || !strings.HasPrefix(l, "//")
		}
		if !code {
			continue
		}
		n++
		if !strings.Contains(tested, snippet) {
			t.Errorf("README snippet is not in readme_test.go:\n%s", m[2])
		}
	}
	if n == 0 {
		t.Fatal("no Go snippets found in the README")
	}
}

// TestReadmeSchemaAndGeneratedAPI checks that the README's schema is
// movie.hollow and that movieapi is what codegen generates from it.
func TestReadmeSchemaAndGeneratedAPI(t *testing.T) {
	readme := readFile(t, "../../README.md")
	file := readFile(t, "movie.hollow")
	found := false
	for _, m := range fence.FindAllStringSubmatch(readme, -1) {
		if m[1] == "txt" && strings.Contains(m[2], "@PrimaryKey") {
			found = true
			if m[2] != file {
				t.Errorf("README schema differs from movie.hollow:\n%s", m[2])
			}
		}
	}
	if !found {
		t.Fatal("no schema found in the README")
	}
	schemas, err := schema.ParseAll(file)
	if err != nil {
		t.Fatal(err)
	}
	want, err := codegen.Generate(schemas, codegen.Config{Package: "movieapi", APIName: "MovieAPI", License: "Apache-2.0"})
	if err != nil {
		t.Fatal(err)
	}
	if got := readFile(t, "movieapi/api_gen.go"); !bytes.Equal([]byte(got), want) {
		t.Error("movieapi/api_gen.go is stale; regenerate it with: go run ./cmd/hollow-codegen --license Apache-2.0 --api-name MovieAPI -o internal/readme/movieapi/api_gen.go movieapi internal/readme/movie.hollow")
	}
}
