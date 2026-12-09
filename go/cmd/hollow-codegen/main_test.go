package main

import (
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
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
	if !strings.Contains(string(out), "type HollowAPI struct") {
		t.Fatalf("generated output missing default API facade:\n%s", out)
	}
	if !strings.Contains(string(out), "const MovieHollowTypeName = \"Movie\"") {
		t.Fatalf("generated output missing generated type-name constant:\n%s", out)
	}
	if !strings.Contains(string(out), "func (a HollowAPI) MovieFieldIndex(fields ...string) (*index.FieldIndex, error)") {
		t.Fatalf("generated output missing field index helper:\n%s", out)
	}
	if !strings.Contains(string(out), "func (a HollowAPI) FindMovieMatchesByField(fields []string, values ...any) []Movie") {
		t.Fatalf("generated output missing field match helper:\n%s", out)
	}
	if !strings.Contains(string(out), "func (r Movie) IsTitleEqual(value string) bool") {
		t.Fatalf("generated output missing string equality helper:\n%s", out)
	}
	if !strings.Contains(string(out), "func (a HollowAPI) FindMovieMatchesById(value int64) []Movie") {
		t.Fatalf("generated output missing typed field match helper:\n%s", out)
	}
	if !strings.Contains(string(out), "func (a HollowAPI) MovieRecords() []Movie") {
		t.Fatalf("generated output missing record iteration helper:\n%s", out)
	}
	if !strings.Contains(string(out), "type MovieTypeAPI struct") {
		t.Fatalf("generated output missing generated type API:\n%s", out)
	}
	if !strings.Contains(string(out), "type MovieDataAccessor struct") {
		t.Fatalf("generated output missing generated data accessor:\n%s", out)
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
	if !strings.Contains(string(out), "func (r Movie) GetId() (int64, bool)") {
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
	if !strings.Contains(string(out), "func (a HollowAPI) FindMovieRecordByPrimaryKey(id int64) (MovieRecord, bool)") {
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

func TestHollowCodegenCommandFromGoSourceErrorsOnUnsupportedSlice(t *testing.T) {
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
	if err == nil {
		t.Fatalf("expected go run failure for unsupported slice field:\n%s", out)
	}
	if !strings.Contains(string(out), "slice type is unsupported") {
		t.Fatalf("expected unsupported slice error, got:\n%s", out)
	}
}
