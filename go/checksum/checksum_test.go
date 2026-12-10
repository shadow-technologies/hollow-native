// SPDX-License-Identifier: Apache-2.0

package checksum

import (
	"bytes"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

func TestChecksumMatchesJavaForGoSnapshot(t *testing.T) {
	engine := write.New()
	stringA, err := engine.AddString("a")
	if err != nil {
		t.Fatalf("AddString(a) error = %v", err)
	}
	stringB, err := engine.AddString("b")
	if err != nil {
		t.Fatalf("AddString(b) error = %v", err)
	}
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "name", Type: schema.Reference, ReferencedType: "String"},
	}, "id"))
	if err := engine.AddType(movieSchema); err != nil {
		t.Fatalf("AddType(Movie) error = %v", err)
	}
	if _, err := engine.Add("Movie", write.Record{"id": int64(1), "name": write.Ref(stringA)}); err != nil {
		t.Fatalf("Add(Movie) error = %v", err)
	}
	if _, err := engine.Add("Movie", write.Record{"id": int64(2), "name": write.Ref(stringB)}); err != nil {
		t.Fatalf("Add(Movie) error = %v", err)
	}
	var buf bytes.Buffer
	if err := engine.WriteSnapshot(&buf); err != nil {
		t.Fatalf("WriteSnapshot() error = %v", err)
	}
	readEngine, err := read.ReadSnapshot(bytes.NewReader(buf.Bytes()))
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	goChecksum := ForEngine(readEngine)

	dir := t.TempDir()
	snapshot := filepath.Join(dir, "snapshot.bin")
	if err := os.WriteFile(snapshot, buf.Bytes(), 0o644); err != nil {
		t.Fatalf("write snapshot: %v", err)
	}
	cmd := exec.Command("../../tools/java-fixtures/print-checksum.sh", snapshot)
	cmd.Dir = "."
	output, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("Java checksum failed: %v\n%s", err, output)
	}
	fields := strings.Fields(string(output))
	javaChecksum, err := strconv.ParseInt(fields[len(fields)-1], 10, 32)
	if err != nil {
		t.Fatalf("parse Java checksum %q: %v", output, err)
	}
	if goChecksum != int32(javaChecksum) {
		t.Fatalf("Go checksum = %d, Java checksum = %d", goChecksum, int32(javaChecksum))
	}
}

func must(s schema.Schema, err error) schema.Schema {
	if err != nil {
		panic(err)
	}
	return s
}
