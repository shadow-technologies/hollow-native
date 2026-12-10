// SPDX-License-Identifier: Apache-2.0

package read

import (
	"os"
	"path/filepath"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/schema"
)

func TestTypeFilterBuilderRecursiveInclude(t *testing.T) {
	schemas := typeFilterTestSchemas()
	filter := NewTypeFilter().ExcludeAll().IncludeRecursive("Root").Resolve(schemas)

	for _, typeName := range []string{"Root", "Child", "Leaf", "ChildList", "ChildSet", "ChildMap"} {
		if !filter.IncludesType(typeName) {
			t.Fatalf("IncludesType(%s) = false, want true", typeName)
		}
	}
	if !filter.IncludesField("Root", "score") {
		t.Fatalf("IncludesField(Root, score) = false, want true")
	}
}

func TestTypeFilterBuilderFieldRecursiveInclude(t *testing.T) {
	schemas := typeFilterTestSchemas()
	filter := NewTypeFilter().ExcludeAll().IncludeFieldRecursive("Root", "child").Resolve(schemas)

	if !filter.IncludesType("Root") {
		t.Fatalf("IncludesType(Root) = false, want true")
	}
	if !filter.IncludesField("Root", "child") {
		t.Fatalf("IncludesField(Root, child) = false, want true")
	}
	if filter.IncludesField("Root", "list") {
		t.Fatalf("IncludesField(Root, list) = true, want false")
	}
	if !filter.IncludesType("Child") {
		t.Fatalf("IncludesType(Child) = false, want true")
	}
	if !filter.IncludesType("Leaf") {
		t.Fatalf("IncludesType(Leaf) = false, want true")
	}
	if filter.IncludesType("ChildList") {
		t.Fatalf("IncludesType(ChildList) = true, want false")
	}
}

func TestTypeFilterBuilderRulePrecedence(t *testing.T) {
	schemas := typeFilterTestSchemas()
	filter := NewTypeFilter().
		ExcludeAll().
		IncludeRecursive("Root").
		ExcludeRecursive("Child").
		Include("Leaf").
		Resolve(schemas)

	if !filter.IncludesType("Root") {
		t.Fatalf("IncludesType(Root) = false, want true")
	}
	if filter.IncludesType("Child") {
		t.Fatalf("IncludesType(Child) = true, want false")
	}
	if !filter.IncludesType("Leaf") {
		t.Fatalf("IncludesType(Leaf) = false, want true")
	}
}

func TestReadSnapshotWithJavaStyleRecursiveTypeFilter(t *testing.T) {
	f, err := os.Open(filepath.Join("..", "testdata", "java-fixtures", "blobs", "snapshot-1.bin"))
	if err != nil {
		t.Fatalf("open Java snapshot fixture: %v", err)
	}
	defer f.Close()

	filter := NewTypeFilter().ExcludeAll().IncludeRecursive("MovieRecord").Build()
	engine, err := ReadSnapshotWithFilter(f, filter)
	if err != nil {
		t.Fatalf("ReadSnapshotWithFilter() error = %v", err)
	}
	if _, ok := engine.Type("MovieRecord"); !ok {
		t.Fatalf("MovieRecord should be retained")
	}
	if _, ok := engine.Type("String"); !ok {
		t.Fatalf("String should be retained by recursive include")
	}
	if _, ok := engine.Type("CollectionRecord"); ok {
		t.Fatalf("CollectionRecord should be filtered out")
	}
}

func TestReadSnapshotWithJavaStyleFieldFilter(t *testing.T) {
	f, err := os.Open(filepath.Join("..", "testdata", "java-fixtures", "blobs", "snapshot-1.bin"))
	if err != nil {
		t.Fatalf("open Java snapshot fixture: %v", err)
	}
	defer f.Close()

	filter := NewTypeFilter().ExcludeAll().IncludeField("MovieRecord", "id").Build()
	engine, err := ReadSnapshotWithFilter(f, filter)
	if err != nil {
		t.Fatalf("ReadSnapshotWithFilter() error = %v", err)
	}
	typ, ok := engine.Type("MovieRecord")
	if !ok {
		t.Fatalf("MovieRecord missing")
	}
	if _, ok := typ.Object.ReadLong(0, "id"); !ok {
		t.Fatalf("included field id missing")
	}
	if _, ok := typ.Object.ReadInt(0, "rating"); ok {
		t.Fatalf("filtered field rating should be unavailable")
	}
}

func typeFilterTestSchemas() []schema.Schema {
	return []schema.Schema{
		mustTypeFilterSchema(schema.Object("Root", []schema.Field{
			{Name: "child", Type: schema.Reference, ReferencedType: "Child"},
			{Name: "list", Type: schema.Reference, ReferencedType: "ChildList"},
			{Name: "set", Type: schema.Reference, ReferencedType: "ChildSet"},
			{Name: "map", Type: schema.Reference, ReferencedType: "ChildMap"},
			{Name: "score", Type: schema.Int},
		})),
		mustTypeFilterSchema(schema.Object("Child", []schema.Field{
			{Name: "leaf", Type: schema.Reference, ReferencedType: "Leaf"},
		})),
		mustTypeFilterSchema(schema.Object("Leaf", []schema.Field{
			{Name: "value", Type: schema.Long},
		})),
		mustTypeFilterSchema(schema.List("ChildList", "Child")),
		mustTypeFilterSchema(schema.Set("ChildSet", "Child")),
		mustTypeFilterSchema(schema.Map("ChildMap", "Child", "Leaf")),
	}
}

func mustTypeFilterSchema(s schema.Schema, err error) schema.Schema {
	if err != nil {
		panic(err)
	}
	return s
}
