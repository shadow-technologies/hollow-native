package write

import (
	"bytes"
	"math/rand"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"testing"

	gochecksum "github.com/shadow-technologies/hollow-native/go/checksum"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

func TestRandomObjectSnapshotsMatchJavaChecksums(t *testing.T) {
	rng := rand.New(rand.NewSource(7))
	for iteration := 0; iteration < 8; iteration++ {
		t.Run(strconv.Itoa(iteration), func(t *testing.T) {
			engine := New()
			s := must(schema.Object("RandRecord", []schema.Field{
				{Name: "id", Type: schema.Long},
				{Name: "score", Type: schema.Int},
				{Name: "enabled", Type: schema.Boolean},
				{Name: "name", Type: schema.Reference, ReferencedType: "String"},
			}, "id"))
			if err := engine.AddType(s); err != nil {
				t.Fatalf("AddType() error = %v", err)
			}
			recordCount := 1 + rng.Intn(8)
			for i := 0; i < recordCount; i++ {
				name, err := engine.AddString("name-" + strconv.Itoa(rng.Intn(1000)))
				if err != nil {
					t.Fatalf("AddString() error = %v", err)
				}
				if _, err := engine.Add("RandRecord", Record{
					"id":      int64(i + 1),
					"score":   int32(rng.Intn(2000) - 1000),
					"enabled": rng.Intn(2) == 0,
					"name":    Ref(name),
				}); err != nil {
					t.Fatalf("Add() error = %v", err)
				}
			}
			var buf bytes.Buffer
			if err := engine.WriteSnapshot(&buf); err != nil {
				t.Fatalf("WriteSnapshot() error = %v", err)
			}
			readEngine, err := read.ReadSnapshot(bytes.NewReader(buf.Bytes()))
			if err != nil {
				t.Fatalf("ReadSnapshot() error = %v", err)
			}
			goChecksum := gochecksum.ForEngine(readEngine)
			javaChecksum := javaChecksumForBytes(t, buf.Bytes())
			if goChecksum != javaChecksum {
				t.Fatalf("Go checksum = %d, Java checksum = %d", goChecksum, javaChecksum)
			}
		})
	}
}

func javaChecksumForBytes(t *testing.T, data []byte) int32 {
	t.Helper()
	dir := t.TempDir()
	snapshot := filepath.Join(dir, "snapshot.bin")
	if err := os.WriteFile(snapshot, data, 0o644); err != nil {
		t.Fatalf("write snapshot: %v", err)
	}
	cmd := exec.Command("../../tools/java-fixtures/print-checksum.sh", snapshot)
	cmd.Dir = "."
	output, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("Java checksum failed: %v\n%s", err, output)
	}
	fields := strings.Fields(string(output))
	value, err := strconv.ParseInt(fields[len(fields)-1], 10, 32)
	if err != nil {
		t.Fatalf("parse Java checksum: %v\n%s", err, output)
	}
	return int32(value)
}
