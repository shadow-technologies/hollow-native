// SPDX-License-Identifier: Apache-2.0

package main

import (
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
)

func TestHollowQueryCommand(t *testing.T) {
	snapshot := filepath.Join("..", "..", "testdata", "java-fixtures", "blobs", "snapshot-1.bin")
	cmd := exec.Command("go", "run", ".", snapshot, "MovieRecord", "title.value", "Second")
	out, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("go run failed: %v\n%s", err, out)
	}
	if strings.TrimSpace(string(out)) != "MovieRecord 1" {
		t.Fatalf("output = %q, want MovieRecord 1", out)
	}
}

func TestHollowQueryUniqueSubcommand(t *testing.T) {
	snapshot := filepath.Join("..", "..", "testdata", "java-fixtures", "blobs", "snapshot-1.bin")
	cmd := exec.Command("go", "run", ".", "unique", snapshot, "MovieRecord", "id", "2")
	out, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("go run unique failed: %v\n%s", err, out)
	}
	if strings.TrimSpace(string(out)) != "MovieRecord 1" {
		t.Fatalf("output = %q, want MovieRecord 1", out)
	}
}

func TestHollowQueryHashSubcommand(t *testing.T) {
	snapshot := filepath.Join("..", "..", "testdata", "java-fixtures", "blobs", "snapshot-1.bin")
	cmd := exec.Command("go", "run", ".", "hash", snapshot, "MovieRecord", "title.value", "rating", "200")
	out, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("go run hash failed: %v\n%s", err, out)
	}
	if strings.TrimSpace(string(out)) != "Second" {
		t.Fatalf("output = %q, want Second", out)
	}
}

func TestHollowQueryHashSubcommandFastPath(t *testing.T) {
	snapshot := filepath.Join("..", "..", "testdata", "java-fixtures", "blobs", "snapshot-1.bin")
	cmd := exec.Command("go", "run", ".", "hash", snapshot, "MovieRecord", "", "id", "2")
	out, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("go run hash fast-path failed: %v\n%s", err, out)
	}
	if strings.TrimSpace(string(out)) != "1" {
		t.Fatalf("output = %q, want 1", out)
	}
}

func TestHollowQueryPrimarySubcommand(t *testing.T) {
	snapshot := filepath.Join("..", "..", "testdata", "java-fixtures", "blobs", "snapshot-1.bin")
	cmd := exec.Command("go", "run", ".", "primary", snapshot, "MovieRecord", "2")
	out, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("go run primary failed: %v\n%s", err, out)
	}
	if strings.TrimSpace(string(out)) != "MovieRecord 1" {
		t.Fatalf("output = %q, want MovieRecord 1", out)
	}
}

func TestHollowQueryMatchSubcommands(t *testing.T) {
	snapshot := filepath.Join("..", "..", "testdata", "java-fixtures", "blobs", "snapshot-1.bin")
	matchTypeCmd := exec.Command("go", "run", ".", "match-type", snapshot, "MovieRecord", "id", "2")
	matchTypeOut, err := matchTypeCmd.CombinedOutput()
	if err != nil {
		t.Fatalf("go run match-type failed: %v\n%s", err, matchTypeOut)
	}
	if strings.TrimSpace(string(matchTypeOut)) != "MovieRecord 1" {
		t.Fatalf("match-type output = %q, want MovieRecord 1", matchTypeOut)
	}
	matchAllCmd := exec.Command("go", "run", ".", "match", snapshot, "id", "2")
	matchAllOut, err := matchAllCmd.CombinedOutput()
	if err != nil {
		t.Fatalf("go run match failed: %v\n%s", err, matchAllOut)
	}
	if !strings.Contains(string(matchAllOut), "MovieRecord 1") {
		t.Fatalf("match output = %q, want to contain MovieRecord 1", matchAllOut)
	}
}
