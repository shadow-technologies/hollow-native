package hollowtest

import (
	"path/filepath"
	"testing"
)

func TestLoadJavaFixtureManifest(t *testing.T) {
	manifest, err := LoadManifest(filepath.Join("..", "testdata", "java-fixtures", "manifest.json"))
	if err != nil {
		t.Fatalf("LoadManifest() error = %v", err)
	}
	if manifest.Generator != "HollowFixtureGenerator" {
		t.Fatalf("generator = %q", manifest.Generator)
	}
	if len(manifest.FixturesByType("schema")) != 4 {
		t.Fatalf("schema fixture count = %d, want 4", len(manifest.FixturesByType("schema")))
	}
	fixture, err := manifest.MustFind("schema", "Movie")
	if err != nil {
		t.Fatalf("MustFind() error = %v", err)
	}
	if got := filepath.Base(manifest.Path(fixture)); got != "Movie.schema.bin" {
		t.Fatalf("Path() base = %q, want Movie.schema.bin", got)
	}
}
