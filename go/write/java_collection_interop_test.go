package write

import (
	"os"
	"os/exec"
	"path/filepath"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/schema"
)

func TestJavaReadsGoProducedCollectionSnapshot(t *testing.T) {
	verifyCollectionSnapshot(t, false)
}

func TestJavaReadsGoProducedShardedCollectionSnapshot(t *testing.T) {
	verifyCollectionSnapshot(t, true)
}

func verifyCollectionSnapshot(t *testing.T, sharded bool) {
	t.Helper()
	engine := New()
	stringA, err := engine.AddString("a")
	if err != nil {
		t.Fatalf("AddString(a) error = %v", err)
	}
	stringB, err := engine.AddString("b")
	if err != nil {
		t.Fatalf("AddString(b) error = %v", err)
	}
	for _, s := range []schema.Schema{
		must(schema.List("StringList", "String")),
		must(schema.Set("StringSet", "String")),
		must(schema.Map("StringMap", "String", "String")),
	} {
		numShards := int32(1)
		if sharded {
			numShards = 4
		}
		if err := engine.AddTypeWithShards(s, numShards); err != nil {
			t.Fatalf("AddType(%s) error = %v", s.Name, err)
		}
	}
	count := 1
	if sharded {
		count = 8
	}
	for i := 0; i < count; i++ {
		if _, err := engine.AddList("StringList", []Ref{Ref(stringA), Ref(stringB)}); err != nil {
			t.Fatalf("AddList() error = %v", err)
		}
		if _, err := engine.AddSet("StringSet", []Ref{Ref(stringA), Ref(stringB)}); err != nil {
			t.Fatalf("AddSet() error = %v", err)
		}
		if _, err := engine.AddMap("StringMap", []MapEntry{{Key: Ref(stringA), Value: Ref(stringB)}}); err != nil {
			t.Fatalf("AddMap() error = %v", err)
		}
	}

	dir := t.TempDir()
	snapshot := filepath.Join(dir, "collections.bin")
	writeFile(t, snapshot, func(f *os.File) error { return engine.WriteSnapshot(f) })
	cmd := exec.Command("../../tools/java-fixtures/verify-collections.sh", snapshot)
	cmd.Dir = "."
	output, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("Java collections verifier failed: %v\n%s", err, output)
	}
}
