// SPDX-License-Identifier: Apache-2.0

package parity

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"

	"github.com/shadow-technologies/hollow-native/go/parity/scenario"
)

// CollectionEvolutionCase produces a version both drivers can restore.
// The collections are deliberately empty. Changing A.id forces a publishing
// cycle so the integrity check must still examine the collection schemas.
func CollectionEvolutionCase() Case {
	return Case{Scenario: &scenario.Scenario{
		Name: "collection-evolution",
		Schema: `A { int id; int alt; } B { int id; int alt; }
			Rows List<A>;
			Tags Set<A>;
			Pairs Map<A,A>;
			Members Set<A> @HashKey(id,alt);
			Owners Map<A,B> @HashKey(id);`,
		Cycles: []scenario.Cycle{collectionCycle(1)},
	}}
}

func collectionCycle(version int64) scenario.Cycle {
	return scenario.Cycle{Version: version, Records: []scenario.Record{
		{Type: "A", Data: map[string]any{"id": version}},
	}}
}

// CollectionEvolutionCheck branches from version 1 for every change. A
// successful control must publish a delta. A failed command only counts as
// a rejection if it reports an integrity failure naming the changed type.
func CollectionEvolutionCheck() Check {
	return Check{"produce/collection-schema", "a restored producer rejects incompatible collection schemas at integrity checking", checkCollectionEvolution}
}

func checkCollectionEvolution(e *Env) error {
	impl, err := e.needImpl()
	if err != nil {
		return err
	}
	var problems []string
	var attempts int
	for _, trial := range []struct{ name, before, after, reject string }{
		{"control", "int alt;", "int alt; int extra;", ""},
		{"list-element", "Rows List<A>", "Rows List<B>", "Rows"},
		{"set-element", "Tags Set<A>", "Tags Set<B>", "Tags"},
		{"map-key", "Pairs Map<A,A>", "Pairs Map<B,A>", "Pairs"},
		{"map-value", "Pairs Map<A,A>", "Pairs Map<A,B>", "Pairs"},
		{"add-hash-key", "Tags Set<A>", "Tags Set<A> @HashKey(id)", "Tags"},
		{"drop-hash-key", "Owners Map<A,B> @HashKey(id)", "Owners Map<A,B>", "Owners"},
		{"change-hash-key", "Owners Map<A,B> @HashKey(id)", "Owners Map<A,B> @HashKey(alt)", "Owners"},
		{"reorder-hash-key", "@HashKey(id,alt)", "@HashKey(alt,id)", "Members"},
	} {
		dir := filepath.Join(e.dir, trial.name)
		model := strings.Replace(e.Case.Scenario.Schema, trial.before, trial.after, 1)
		if model == e.Case.Scenario.Schema {
			return fmt.Errorf("%s did not change the model", trial.name)
		}
		next := scenario.Scenario{Name: trial.name, Schema: model, Cycles: []scenario.Cycle{collectionCycle(2)}}
		path, err := next.Save(filepath.Join(dir, "scenario"))
		if err != nil {
			return err
		}
		for _, side := range []struct {
			driver Driver
			store  *Store
		}{{e.suite.Ref, e.RefStore}, {e.suite.Impl, impl}} {
			out := filepath.Join(dir, "blobs-"+side.driver.Name())
			if err := os.CopyFS(out, os.DirFS(side.store.Dir)); err != nil {
				return err
			}
			err := e.suite.run(side.driver, "produce", "--scenario", path, "--out", out, "--restore-version", "1")
			if trial.reject == "" {
				if err != nil {
					return fmt.Errorf("%s failed the compatible change: %w", side.driver.Name(), err)
				}
				store, err := ListStore(out)
				if err != nil {
					return err
				}
				if store.Deltas[1] != 2 || store.Reverse[2] != 1 || store.Sizes["snapshot-2"] == 0 {
					return fmt.Errorf("%s failed to continue the control chain: %s", side.driver.Name(), store.Inventory())
				}
				continue
			}
			attempts++
			if !rejectedCollection(err, trial.reject) {
				problems = append(problems, fmt.Sprintf("%s %s: expected integrity failure for %s, got %v",
					side.driver.Name(), trial.name, trial.reject, err))
			}
		}
	}
	return joinProblems(problems, attempts, "producer attempts")
}

func rejectedCollection(err error, name string) bool {
	if err == nil {
		return false
	}
	return strings.Contains(err.Error(), "cannot calculate checksum with unequal schemas: "+name) ||
		strings.Contains(err.Error(), "integrity check failed: incompatible schemas for "+name)
}
