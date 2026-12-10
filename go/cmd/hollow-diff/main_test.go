// SPDX-License-Identifier: Apache-2.0

package main

import (
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

func TestHollowDiffCommand(t *testing.T) {
	dir := t.TempDir()
	before := filepath.Join(dir, "before.bin")
	after := filepath.Join(dir, "after.bin")
	writeSnapshot(t, before, int64(1))
	writeSnapshot(t, after, int64(2))

	cmd := exec.Command("go", "run", ".", before, after)
	out, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("go run failed: %v\n%s", err, out)
	}
	if !strings.Contains(string(out), `"Modified"`) {
		t.Fatalf("output missing Modified field:\n%s", out)
	}
}

func writeSnapshot(t *testing.T, path string, id int64) {
	t.Helper()
	engine := write.New()
	objectSchema := must(schema.Object("Movie", []schema.Field{{Name: "id", Type: schema.Long}}, "id"))
	if err := engine.AddType(objectSchema); err != nil {
		t.Fatalf("AddType() error = %v", err)
	}
	if _, err := engine.Add("Movie", write.Record{"id": id}); err != nil {
		t.Fatalf("Add() error = %v", err)
	}
	f, err := os.Create(path)
	if err != nil {
		t.Fatalf("create snapshot: %v", err)
	}
	if err := engine.WriteSnapshot(f); err != nil {
		_ = f.Close()
		t.Fatalf("WriteSnapshot() error = %v", err)
	}
	if err := f.Close(); err != nil {
		t.Fatalf("close snapshot: %v", err)
	}
}

func must(s schema.Schema, err error) schema.Schema {
	if err != nil {
		panic(err)
	}
	return s
}
