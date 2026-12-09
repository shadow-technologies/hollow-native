package read

import (
	"os"
	"path/filepath"
	"testing"
)

func TestReadJavaSnapshotFixturesStructurally(t *testing.T) {
	for _, name := range []string{"snapshot-1.bin", "snapshot-2.bin"} {
		t.Run(name, func(t *testing.T) {
			f, err := os.Open(filepath.Join("..", "testdata", "java-fixtures", "blobs", name))
			if err != nil {
				t.Fatalf("open Java snapshot fixture: %v", err)
			}
			defer f.Close()

			engine, err := ReadSnapshot(f)
			if err != nil {
				t.Fatalf("ReadSnapshot() error = %v", err)
			}
			if len(engine.Types) < 2 {
				t.Fatalf("type count = %d, want at least 2", len(engine.Types))
			}
			if !hasType(engine, "MovieRecord") {
				t.Fatalf("snapshot types = %v, want MovieRecord", typeNames(engine))
			}
			if !hasType(engine, "String") {
				t.Fatalf("snapshot types = %v, want String", typeNames(engine))
			}
		})
	}
}

func TestReadJavaMovieRecordFields(t *testing.T) {
	f, err := os.Open(filepath.Join("..", "testdata", "java-fixtures", "blobs", "snapshot-1.bin"))
	if err != nil {
		t.Fatalf("open Java snapshot fixture: %v", err)
	}
	defer f.Close()

	engine, err := ReadSnapshot(f)
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	movieType, ok := engine.Type("MovieRecord")
	if !ok || movieType.Object == nil {
		t.Fatalf("MovieRecord object type missing")
	}
	stringType, ok := engine.Type("String")
	if !ok || stringType.Object == nil {
		t.Fatalf("String object type missing")
	}

	id, ok := movieType.Object.ReadLong(0, "id")
	if !ok || id != 1 {
		t.Fatalf("MovieRecord[0].id = %d/%v, want 1/true", id, ok)
	}
	rating, ok := movieType.Object.ReadInt(1, "rating")
	if !ok || rating != 200 {
		t.Fatalf("MovieRecord[1].rating = %d/%v, want 200/true", rating, ok)
	}
	titleOrdinal, ok := movieType.Object.ReadOrdinal(0, "title")
	if !ok {
		t.Fatalf("MovieRecord[0].title ordinal missing")
	}
	title, ok := stringType.Object.ReadString(titleOrdinal, "value")
	if !ok || title != "First" {
		t.Fatalf("String[%d].value = %q/%v, want First/true", titleOrdinal, title, ok)
	}
}

func TestReadJavaSnapshotWithoutRecordsStillSupportsTypedReads(t *testing.T) {
	f, err := os.Open(filepath.Join("..", "testdata", "java-fixtures", "blobs", "snapshot-1.bin"))
	if err != nil {
		t.Fatalf("open Java snapshot fixture: %v", err)
	}
	defer f.Close()

	engine, err := ReadSnapshotWithoutRecords(f)
	if err != nil {
		t.Fatalf("ReadSnapshotWithoutRecords() error = %v", err)
	}
	movieType, ok := engine.Type("MovieRecord")
	if !ok || movieType.Object == nil {
		t.Fatalf("MovieRecord object type missing")
	}
	id, ok := movieType.Object.ReadLong(0, "id")
	if !ok || id != 1 {
		t.Fatalf("MovieRecord[0].id = %d/%v, want 1/true", id, ok)
	}
	rating, ok := movieType.Object.ReadInt(1, "rating")
	if !ok || rating != 200 {
		t.Fatalf("MovieRecord[1].rating = %d/%v, want 200/true", rating, ok)
	}
}

func TestReadJavaDeltaFixturesStructurally(t *testing.T) {
	for _, name := range []string{"delta-1-2.bin", "reverse-delta-2-1.bin"} {
		t.Run(name, func(t *testing.T) {
			f, err := os.Open(filepath.Join("..", "testdata", "java-fixtures", "blobs", name))
			if err != nil {
				t.Fatalf("open Java delta fixture: %v", err)
			}
			defer f.Close()

			engine, err := ReadDelta(f)
			if err != nil {
				t.Fatalf("ReadDelta() error = %v", err)
			}
			if len(engine.Types) < 2 {
				t.Fatalf("type count = %d, want at least 2", len(engine.Types))
			}
			if !hasType(engine, "MovieRecord") {
				t.Fatalf("delta types = %v, want MovieRecord", typeNames(engine))
			}
		})
	}
}

func TestReadJavaCollectionFields(t *testing.T) {
	f, err := os.Open(filepath.Join("..", "testdata", "java-fixtures", "blobs", "snapshot-1.bin"))
	if err != nil {
		t.Fatalf("open Java snapshot fixture: %v", err)
	}
	defer f.Close()

	engine, err := ReadSnapshot(f)
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	collectionType, ok := engine.Type("CollectionRecord")
	if !ok || collectionType.Object == nil {
		t.Fatalf("CollectionRecord object type missing; types=%v", typeNames(engine))
	}
	stringType, ok := engine.Type("String")
	if !ok || stringType.Object == nil {
		t.Fatalf("String object type missing")
	}

	namesOrdinal, ok := collectionType.Object.ReadOrdinal(0, "names")
	if !ok {
		t.Fatalf("CollectionRecord[0].names ordinal missing")
	}
	namesType := mustType(t, engine, collectionType.Object.Schema.Fields[collectionType.Object.FieldIndex("names")].ReferencedType)
	nameOrdinals := namesType.List.Elements(namesOrdinal)
	if got := readStringValue(t, stringType.Object, nameOrdinals[0]); got != "alpha" {
		t.Fatalf("first list element = %q, want alpha", got)
	}

	tagsOrdinal, ok := collectionType.Object.ReadOrdinal(0, "tags")
	if !ok {
		t.Fatalf("CollectionRecord[0].tags ordinal missing")
	}
	tagsType := mustType(t, engine, collectionType.Object.Schema.Fields[collectionType.Object.FieldIndex("tags")].ReferencedType)
	tagOrdinals := tagsType.Set.Elements(tagsOrdinal)
	if len(tagOrdinals) != 2 {
		t.Fatalf("set element count = %d, want 2", len(tagOrdinals))
	}

	attributesOrdinal, ok := collectionType.Object.ReadOrdinal(0, "attributes")
	if !ok {
		t.Fatalf("CollectionRecord[0].attributes ordinal missing")
	}
	attributesType := mustType(t, engine, collectionType.Object.Schema.Fields[collectionType.Object.FieldIndex("attributes")].ReferencedType)
	entries := attributesType.Map.Entries(attributesOrdinal)
	if len(entries) != 2 {
		t.Fatalf("map entry count = %d, want 2", len(entries))
	}
}

func mustType(t *testing.T, engine Engine, name string) TypeState {
	t.Helper()
	typ, ok := engine.Type(name)
	if !ok {
		t.Fatalf("type %s missing; types=%v", name, typeNames(engine))
	}
	return typ
}

func readStringValue(t *testing.T, object *ObjectState, ordinal int32) string {
	t.Helper()
	value, ok := object.ReadString(ordinal, "value")
	if !ok {
		t.Fatalf("String[%d].value missing", ordinal)
	}
	return value
}

func hasType(engine Engine, name string) bool {
	for _, typ := range engine.Types {
		if typ.Schema.Name == name {
			return true
		}
	}
	return false
}

func typeNames(engine Engine) []string {
	names := make([]string, 0, len(engine.Types))
	for _, typ := range engine.Types {
		names = append(names, typ.Schema.Name)
	}
	return names
}
