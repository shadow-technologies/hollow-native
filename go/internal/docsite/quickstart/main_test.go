// SPDX-License-Identifier: Apache-2.0

package main

import (
	"bytes"
	"context"
	"os"
	"testing"
	"time"
)

// TestRun runs the first-run program and compares what it prints with the
// output the page quotes (TestDocsOutputBlocksAreTested in package docsite
// checks the page against the same file).
func TestRun(t *testing.T) {
	var out bytes.Buffer
	if err := run(context.Background(), t.TempDir(), 3, 10*time.Millisecond, &out); err != nil {
		t.Fatal(err)
	}
	const golden = "../testdata/output/quick-start.txt"
	if os.Getenv("DOCSITE_UPDATE") != "" {
		if err := os.WriteFile(golden, out.Bytes(), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	want, err := os.ReadFile(golden)
	if err != nil {
		t.Fatal(err)
	}
	if got := out.String(); got != string(want) {
		t.Errorf("output changed; got:\n%s\nwant:\n%s", got, want)
	}
}
