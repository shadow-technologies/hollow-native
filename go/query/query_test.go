// SPDX-License-Identifier: Apache-2.0

package query

import (
	"bytes"
	"os"
	"path/filepath"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

func TestFieldEqualsMatchesNestedJavaFixtureField(t *testing.T) {
	engine := javaFixtureEngine(t)
	matches, err := FieldEquals(engine, "MovieRecord", "title.value", "Second")
	if err != nil {
		t.Fatalf("FieldEquals() error = %v", err)
	}
	if len(matches) != 1 || matches[0].Ordinal != 1 {
		t.Fatalf("matches = %+v, want ordinal 1", matches)
	}
}

func TestUniqueFindsJavaFixtureRecord(t *testing.T) {
	engine := javaFixtureEngine(t)
	match, ok, err := Unique(engine, "MovieRecord", []string{"id"}, int64(1))
	if err != nil {
		t.Fatalf("Unique() error = %v", err)
	}
	if !ok || match.Ordinal != 0 {
		t.Fatalf("Unique() = %+v/%v, want ordinal 0/true", match, ok)
	}
}

func TestUniqueFindsNestedReferenceKey(t *testing.T) {
	engine := javaFixtureEngine(t)
	match, ok, err := Unique(engine, "MovieRecord", []string{"title.value"}, "Second")
	if err != nil {
		t.Fatalf("Unique() error = %v", err)
	}
	if !ok || match.Ordinal != 1 {
		t.Fatalf("Unique() = %+v/%v, want ordinal 1/true", match, ok)
	}
}

func TestHashSelectFindsSelectedValues(t *testing.T) {
	engine := javaFixtureEngine(t)
	values, err := HashSelect(engine, "MovieRecord", "title.value", []string{"rating"}, int32(200))
	if err != nil {
		t.Fatalf("HashSelect() error = %v", err)
	}
	if len(values) != 1 || values[0] != "Second" {
		t.Fatalf("values = %#v, want [Second]", values)
	}
}

func TestPrimaryKeyFindsSchemaPrimaryKeyMatch(t *testing.T) {
	engine := javaFixtureEngine(t)
	match, ok, err := PrimaryKey(engine, "MovieRecord", int64(2))
	if err != nil {
		t.Fatalf("PrimaryKey() error = %v", err)
	}
	if !ok || match.Ordinal != 1 {
		t.Fatalf("PrimaryKey() = %+v/%v, want ordinal 1/true", match, ok)
	}
}

func TestFieldMatchByTypeParsesLongValues(t *testing.T) {
	engine := javaFixtureEngine(t)
	matches, err := FieldMatchByType(engine, "MovieRecord", "id", "2")
	if err != nil {
		t.Fatalf("FieldMatchByType() error = %v", err)
	}
	if len(matches) != 1 || matches[0].Ordinal != 1 {
		t.Fatalf("matches = %+v, want ordinal 1", matches)
	}
}

func TestFieldMatchAllSearchesAcrossObjectTypes(t *testing.T) {
	engine := fieldMatchEngine(t)
	matches, err := FieldMatchAll(engine, "id", "2")
	if err != nil {
		t.Fatalf("FieldMatchAll() error = %v", err)
	}
	if len(matches) != 2 {
		t.Fatalf("len(matches) = %d, want 2", len(matches))
	}
}

func javaFixtureEngine(t *testing.T) read.Engine {
	t.Helper()
	f, err := os.Open(filepath.Join("..", "testdata", "java-fixtures", "blobs", "snapshot-1.bin"))
	if err != nil {
		t.Fatalf("open Java snapshot fixture: %v", err)
	}
	defer f.Close()
	engine, err := read.ReadSnapshot(f)
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	return engine
}

func fieldMatchEngine(t *testing.T) read.Engine {
	t.Helper()
	writer := write.New()
	movieSchema := mustQuerySchema(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
	}, "id"))
	seriesSchema := mustQuerySchema(schema.Object("Series", []schema.Field{
		{Name: "id", Type: schema.Long},
	}, "id"))
	if err := writer.AddType(movieSchema); err != nil {
		t.Fatalf("AddType(Movie) error = %v", err)
	}
	if err := writer.AddType(seriesSchema); err != nil {
		t.Fatalf("AddType(Series) error = %v", err)
	}
	if _, err := writer.Add("Movie", write.Record{"id": int64(2)}); err != nil {
		t.Fatalf("Add(Movie) error = %v", err)
	}
	if _, err := writer.Add("Series", write.Record{"id": int64(2)}); err != nil {
		t.Fatalf("Add(Series) error = %v", err)
	}
	var snapshot bytes.Buffer
	if err := writer.WriteSnapshot(&snapshot); err != nil {
		t.Fatalf("WriteSnapshot() error = %v", err)
	}
	engine, err := read.ReadSnapshot(bytes.NewReader(snapshot.Bytes()))
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	return engine
}

func mustQuerySchema(s schema.Schema, err error) schema.Schema {
	if err != nil {
		panic(err)
	}
	return s
}
