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

func TestHollowHistoryCommand(t *testing.T) {
	dir := t.TempDir()
	before := filepath.Join(dir, "before.bin")
	after := filepath.Join(dir, "after.bin")
	writeHistorySnapshot(t, before, []write.Record{
		{"id": int64(1), "rating": int32(10)},
		{"id": int64(2), "rating": int32(20)},
	})
	writeHistorySnapshot(t, after, []write.Record{
		{"id": int64(1), "rating": int32(11)},
		nil,
		{"id": int64(3), "rating": int32(30)},
	})

	cmd := exec.Command("go", "run", ".", "Movie", before, after)
	out, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("go run failed: %v\n%s", err, out)
	}
	output := string(out)
	if !strings.Contains(output, `"Added": [`) || !strings.Contains(output, "2") {
		t.Fatalf("output missing added ordinal:\n%s", out)
	}
	if !strings.Contains(output, `"Modified": [`) || !strings.Contains(output, "0") {
		t.Fatalf("output missing modified ordinal:\n%s", out)
	}
}

func TestHollowHistoryCommandIncludesRemovedOrdinals(t *testing.T) {
	dir := t.TempDir()
	before := filepath.Join(dir, "before.bin")
	after := filepath.Join(dir, "after.bin")
	writeHistorySnapshot(t, before, []write.Record{
		{"id": int64(1), "rating": int32(10)},
		{"id": int64(2), "rating": int32(20)},
	})
	writeHistorySnapshot(t, after, []write.Record{
		{"id": int64(1), "rating": int32(10)},
	})

	cmd := exec.Command("go", "run", ".", "Movie", before, after)
	out, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("go run failed: %v\n%s", err, out)
	}
	output := string(out)
	if !strings.Contains(output, `"Removed": [`) || !strings.Contains(output, "1") {
		t.Fatalf("output missing removed ordinal:\n%s", out)
	}
}

func writeHistorySnapshot(t *testing.T, path string, records []write.Record) {
	t.Helper()
	engine := write.New()
	objectSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "rating", Type: schema.Int},
	}, "id"))
	if err := engine.AddType(objectSchema); err != nil {
		t.Fatalf("AddType() error = %v", err)
	}
	for _, record := range records {
		if _, err := engine.Add("Movie", record); err != nil {
			t.Fatalf("Add() error = %v", err)
		}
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
