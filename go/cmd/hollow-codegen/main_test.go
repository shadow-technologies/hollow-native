// SPDX-License-Identifier: Apache-2.0

package main

import (
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/internal/structmap/testmodel"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

func TestHollowCodegenCommand(t *testing.T) {
	dir := t.TempDir()
	schemaPath := filepath.Join(dir, "movie.schema")
	if err := os.WriteFile(schemaPath, []byte("Movie @PrimaryKey(id) {\n\tlong id;\n\tstring title;\n}\nMovieList List<Movie>;"), 0o644); err != nil {
		t.Fatalf("write schema: %v", err)
	}
	cmd := exec.Command("go", "run", ".", "movieapi", schemaPath)
	out, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("go run failed: %v\n%s", err, out)
	}
	if !strings.Contains(string(out), "type Movie struct") {
		t.Fatalf("generated output missing Movie type:\n%s", out)
	}
	if !strings.Contains(string(out), "type MovieList struct") {
		t.Fatalf("generated output missing MovieList type:\n%s", out)
	}
	for _, want := range []string{
		"type HollowAPI struct",
		"func NewHollowAPI(engine read.Engine) *HollowAPI",
		"func BindHollowAPI(c *consumer.Consumer) *api.Binding[*HollowAPI]",
		"func (a *HollowAPI) AllMovie() iter.Seq[Movie]",
		"func (r Movie) Title() (string, bool)",
		"func (r Movie) IsTitleEqual(value string) bool",
		"type MovieTypeAPI struct",
		"type MoviePrimaryKeyIndex struct",
		"func (i *MoviePrimaryKeyIndex) Find(id int64) (Movie, bool)",
		"func (l MovieList) All() iter.Seq2[int, Movie]",
	} {
		if !strings.Contains(string(out), want) {
			t.Fatalf("generated output missing %q:\n%s", want, out)
		}
	}
}

func TestHollowCodegenCommandCustomAPIName(t *testing.T) {
	dir := t.TempDir()
	schemaPath := filepath.Join(dir, "movie.schema")
	if err := os.WriteFile(schemaPath, []byte("Movie @PrimaryKey(id) {\n\tlong id;\n}"), 0o644); err != nil {
		t.Fatalf("write schema: %v", err)
	}
	cmd := exec.Command("go", "run", ".", "--api-name", "movie_dataset", "movieapi", schemaPath)
	out, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("go run failed: %v\n%s", err, out)
	}
	if !strings.Contains(string(out), "type MovieDataset struct") {
		t.Fatalf("generated output missing custom API facade:\n%s", out)
	}
}

func TestHollowCodegenCommandGetterPrefix(t *testing.T) {
	dir := t.TempDir()
	schemaPath := filepath.Join(dir, "movie.schema")
	if err := os.WriteFile(schemaPath, []byte("Movie @PrimaryKey(id) {\n\tlong id;\n}\nActor @PrimaryKey(id) {\n\tlong id;\n}\nMovieActor List<Actor>;"), 0o644); err != nil {
		t.Fatalf("write schema: %v", err)
	}
	cmd := exec.Command("go", "run", ".", "--getter-prefix", "get", "movieapi", schemaPath)
	out, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("go run failed: %v\n%s", err, out)
	}
	if !strings.Contains(string(out), "func (r Movie) GetID() (int64, bool)") {
		t.Fatalf("generated output missing prefixed getter:\n%s", out)
	}
}

func TestHollowCodegenCommandBooleanIsPrefix(t *testing.T) {
	dir := t.TempDir()
	schemaPath := filepath.Join(dir, "movie.schema")
	if err := os.WriteFile(schemaPath, []byte("Movie @PrimaryKey(id) {\n\tlong id;\n\tboolean active;\n}"), 0o644); err != nil {
		t.Fatalf("write schema: %v", err)
	}
	cmd := exec.Command("go", "run", ".", "--boolean-is-prefix", "movieapi", schemaPath)
	out, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("go run failed: %v\n%s", err, out)
	}
	if !strings.Contains(string(out), "func (r Movie) IsActive() (bool, bool)") {
		t.Fatalf("generated output missing boolean is-prefix getter:\n%s", out)
	}
}

func TestHollowCodegenCommandFromGoSource(t *testing.T) {
	dir := t.TempDir()
	modelPath := filepath.Join(dir, "model.go")
	source := `package model

type MovieRecord struct {
	ID          int64  ` + "`hollow:\"id,key\"`" + `
	Title       string ` + "`hollow:\"title\"`" + `
	ReleaseYear int32  ` + "`hollow:\"releaseYear\"`" + `
}
`
	if err := os.WriteFile(modelPath, []byte(source), 0o644); err != nil {
		t.Fatalf("write go source: %v", err)
	}
	cmd := exec.Command("go", "run", ".", "--go-source", modelPath, "--go-type", "MovieRecord", "movieapi")
	out, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("go run failed: %v\n%s", err, out)
	}
	if !strings.Contains(string(out), "type MovieRecord struct") {
		t.Fatalf("generated output missing MovieRecord type:\n%s", out)
	}
	if !strings.Contains(string(out), "func (i *MovieRecordPrimaryKeyIndex) Find(id int64) (MovieRecord, bool)") {
		t.Fatalf("generated output missing typed primary-key finder:\n%s", out)
	}
}

func TestHollowCodegenCommandFromGoSourceAllStructsByDefault(t *testing.T) {
	dir := t.TempDir()
	modelPath := filepath.Join(dir, "model.go")
	source := `package model

type Actor struct {
	ID int64 ` + "`hollow:\"id,key\"`" + `
}

type MovieRecord struct {
	ID    int64 ` + "`hollow:\"id,key\"`" + `
	Lead  Actor ` + "`hollow:\"lead\"`" + `
	Title string ` + "`hollow:\"title\"`" + `
}
`
	if err := os.WriteFile(modelPath, []byte(source), 0o644); err != nil {
		t.Fatalf("write go source: %v", err)
	}
	cmd := exec.Command("go", "run", ".", "--go-source", modelPath, "movieapi")
	out, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("go run failed: %v\n%s", err, out)
	}
	if !strings.Contains(string(out), "type Actor struct") {
		t.Fatalf("generated output missing Actor type:\n%s", out)
	}
	if !strings.Contains(string(out), "type MovieRecord struct") {
		t.Fatalf("generated output missing MovieRecord type:\n%s", out)
	}
}

func TestHollowCodegenCommandFromGoSourceMapsSlices(t *testing.T) {
	dir := t.TempDir()
	modelPath := filepath.Join(dir, "model.go")
	source := `package model

type MovieRecord struct {
	ID     int64    ` + "`hollow:\"id,key\"`" + `
	Genres []string ` + "`hollow:\"genres\"`" + `
}
`
	if err := os.WriteFile(modelPath, []byte(source), 0o644); err != nil {
		t.Fatalf("write go source: %v", err)
	}
	cmd := exec.Command("go", "run", ".", "--go-source", modelPath, "--go-type", "MovieRecord", "movieapi")
	out, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("go run failed: %v\n%s", err, out)
	}
	if !strings.Contains(string(out), "ListOfString") {
		t.Fatalf("generated output has no ListOfString type:\n%s", out)
	}
}

func TestHollowCodegenCommandOutputFile(t *testing.T) {
	dir := t.TempDir()
	schemaPath := filepath.Join(dir, "movie.schema")
	if err := os.WriteFile(schemaPath, []byte("Movie @PrimaryKey(id) {\n\tlong id;\n}"), 0o644); err != nil {
		t.Fatalf("write schema: %v", err)
	}
	outPath := filepath.Join(dir, "api.go")
	cmd := exec.Command("go", "run", ".", "-o", outPath, "movieapi", schemaPath)
	if out, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("go run failed: %v\n%s", err, out)
	}
	data, err := os.ReadFile(outPath)
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(string(data), "type Movie struct") {
		t.Fatalf("output file missing Movie type:\n%s", data)
	}
}

// --go-source derives schemas with the same implementation as
// write.StructSchemas: both, over the same structs, give the same schemas.
func TestGoSourceMatchesStructSchemas(t *testing.T) {
	path := filepath.Join("..", "..", "internal", "structmap", "testmodel", "model.go")
	fromSource, err := schemasFromGoSource(path, "")
	if err != nil {
		t.Fatal(err)
	}
	// The struct types of the file, in the sorted order --go-source maps them.
	prototypes := []any{testmodel.Audit{}, testmodel.Country{}, testmodel.Movie{}, testmodel.Person{}, testmodel.Release{}, testmodel.Studio{}}
	fromReflection, err := write.StructSchemas(prototypes...)
	if err != nil {
		t.Fatal(err)
	}
	render := func(schemas []schema.Schema) string {
		var b strings.Builder
		for _, s := range schemas {
			b.WriteString(s.String())
			b.WriteString("\n")
		}
		return b.String()
	}
	if got, want := render(fromSource), render(fromReflection); got != want {
		t.Fatalf("--go-source schemas\n%s\nwrite.StructSchemas\n%s", got, want)
	}
	if len(fromSource) < 30 {
		t.Fatalf("only %d schemas; the model should exercise every rule", len(fromSource))
	}
	for _, name := range []string{"MovieTitle", "AltTitle", "Genre", "Date", "ProductionCompany", "PeopleByName", "Ratings", "ListOfListOfShort"} {
		if !strings.Contains(render(fromSource), name) {
			t.Errorf("no schema mentions %s", name)
		}
	}
	// The same errors, too.
	dir := t.TempDir()
	bad := filepath.Join(dir, "bad.go")
	src := "package bad\n\ntype Node struct {\n\tNext *Node\n}\n\ntype Typo struct {\n\tID int64 `hollow:\"id,kye\"`\n}\n"
	if err := os.WriteFile(bad, []byte(src), 0o644); err != nil {
		t.Fatal(err)
	}
	if _, err := schemasFromGoSource(bad, "Node"); err == nil || !strings.Contains(err.Error(), "circular") {
		t.Fatalf("a self-referencing struct: %v", err)
	}
	if _, err := schemasFromGoSource(bad, "Typo"); err == nil || !strings.Contains(err.Error(), `"kye"`) {
		t.Fatalf("an unknown tag option: %v", err)
	}
}
