package read

import (
	"os"
	"path/filepath"
	"testing"
)

func TestObjectStateIntFieldCachesResetOnDelta(t *testing.T) {
	f, err := os.Open(filepath.Join("..", "testdata", "java-fixtures", "blobs", "snapshot-1.bin"))
	if err != nil {
		t.Fatalf("open fixture: %v", err)
	}
	defer f.Close()
	engine, err := ReadSnapshot(f)
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	typ, ok := engine.Type("MovieRecord")
	if !ok || typ.Object == nil {
		t.Fatalf("MovieRecord object type missing")
	}
	fieldIdx := typ.Object.FieldIndex("id")
	if fieldIdx < 0 {
		t.Fatalf("id field missing")
	}
	_ = typ.Object.IntFieldUniqueMap(fieldIdx, IntFieldModeLong)
	if len(typ.Object.intFieldMatchesCache) == 0 || len(typ.Object.intFieldUniqueCache) == 0 {
		t.Fatalf("expected int field caches to be populated before delta")
	}
	nextOrdinal := typ.Object.MaxOrdinal + 1
	if err := engine.applyObjectDelta("MovieRecord", objectDelta{
		MaxOrdinal: nextOrdinal,
		Additions:  []int32{nextOrdinal},
		Records:    []map[string]any{{"id": int64(8), "rating": int32(84)}},
	}); err != nil {
		t.Fatalf("applyObjectDelta() error = %v", err)
	}
	typ, ok = engine.Type("MovieRecord")
	if !ok || typ.Object == nil {
		t.Fatalf("MovieRecord object type missing after delta")
	}
	if typ.Object.intFieldMatchesCache != nil || typ.Object.intFieldUniqueCache != nil || typ.Object.intFieldDenseCache != nil {
		t.Fatalf("expected int field caches to be reset after delta")
	}
}
