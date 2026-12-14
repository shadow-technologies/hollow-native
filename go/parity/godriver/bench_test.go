// SPDX-License-Identifier: Apache-2.0

package godriver

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"testing"
)

func TestProduceDigestCountsDistinctRecordsInEveryCycle(t *testing.T) {
	dir := t.TempDir()
	scenario := filepath.Join(dir, "cycles.json")
	out := filepath.Join(dir, "result.json")
	data := `{"name":"counts","schema":"T { int id; }","cycles":[
		{"version":1,"records":[{"type":"T","data":{"id":1}},{"type":"T","data":{"id":1}}]},
		{"version":2,"records":[{"type":"T","data":{"id":1}},{"type":"T","data":{"id":2}}]}
	]}`
	if err := os.WriteFile(scenario, []byte(data), 0600); err != nil {
		t.Fatal(err)
	}
	if err := Run([]string{"bench", "--workload", "produce", "--scenario", scenario, "--iterations", "2", "--out", out}); err != nil {
		t.Fatal(err)
	}
	b, err := os.ReadFile(out)
	if err != nil {
		t.Fatal(err)
	}
	var result benchResult
	if err := json.Unmarshal(b, &result); err != nil {
		t.Fatal(err)
	}
	// The duplicate is stored once. Each iteration has counts 1, then 2.
	if want := fmt.Sprint(((1*31+2)*31+1)*31 + 2); result.Digest != want {
		t.Errorf("digest = %s, want %s", result.Digest, want)
	}
}
