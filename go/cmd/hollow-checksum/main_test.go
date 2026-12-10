// SPDX-License-Identifier: Apache-2.0

package main

import (
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
)

func TestHollowChecksumCommand(t *testing.T) {
	snapshot := filepath.Join("..", "..", "testdata", "java-fixtures", "blobs", "snapshot-1.bin")
	cmd := exec.Command("go", "run", ".", snapshot)
	out, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("go run failed: %v\n%s", err, out)
	}
	if strings.TrimSpace(string(out)) == "" {
		t.Fatalf("checksum output is empty")
	}
}
