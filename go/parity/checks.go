// SPDX-License-Identifier: Apache-2.0

package parity

import (
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"strings"
)

// Checks returns every parity check, in the order they are reported.
//
// Naming: consume/* reads blobs the reference produced; produce/* examines
// blobs the implementation produced; mixed/* hands one delta chain back and
// forth between the two.
func Checks() []Check {
	return []Check{
		{"consume/snapshots", "every reference snapshot loads to the same state", func(e *Env) error {
			return e.sameReaders(e.RefStore, "", e.RefStore.SnapshotSteps(), "ordinal")
		}},
		{"consume/delta-chain", "applying the reference's forward deltas yields the same state at every version", func(e *Env) error {
			return e.sameReaders(e.RefStore, "", needChain(e.RefStore.ForwardSteps()), "ordinal")
		}},
		{"consume/reverse-chain", "applying the reference's reverse deltas yields the same state at every version", func(e *Env) error {
			return e.sameReaders(e.RefStore, "", needChain(e.RefStore.ReverseSteps()), "ordinal")
		}},
		{"consume/round-trip", "forward, backward and forward again over the chain stays in step with the reference", func(e *Env) error {
			forward, reverse := e.RefStore.ForwardSteps(), e.RefStore.ReverseSteps()
			if len(forward) < 2 {
				return ErrNotApplicable
			}
			steps := append(append(append([]string{}, forward...), reverse[1:]...), forward[1:]...)
			return e.sameReaders(e.RefStore, "", steps, "ordinal")
		}},
		{"consume/checksum", "the state checksum matches the reference's for loaded and delta-applied states", func(e *Env) error {
			forward, reverse := e.RefStore.ForwardSteps(), e.RefStore.ReverseSteps()
			steps := append([]string{}, forward...)
			if len(reverse) > 1 {
				steps = append(steps, reverse[1:]...)
			}
			var problems []string
			for _, plan := range [][]string{e.RefStore.SnapshotSteps(), steps} {
				if err := e.sameReaders(e.RefStore, "", plan, "checksum"); err != nil {
					problems = append(problems, err.Error())
				}
			}
			return joinProblems(problems, 2, "plans")
		}},
		{"consume/refresh", "the consumer API reaches each requested version (delta, multi-hop, reverse) with the same state", consumeRefresh},
		{"consume/filter", "type and field filters select the same data", consumeFilter},
		{"consume/query", "primary-key and hash indexes return the same ordinals", func(e *Env) error {
			return consumeQuery(e, "queries", e.Case.Queries)
		}},
		{"consume/hash-key-lookup", "looking a key up inside sets and maps by their hash key finds the same elements and entries", func(e *Env) error {
			return consumeQuery(e, "hash-key-lookups", e.Case.HashKeyLookups)
		}},
		{"consume/generated-api", "records read through the generated typed API are the records the reference sees", func(e *Env) error {
			steps := e.RefStore.ForwardSteps()
			if len(steps) == 0 {
				return ErrNotApplicable
			}
			want, err := e.outputs(side{e.suite.Ref, e.RefStore, "", steps}, "ordinal")
			if err != nil {
				return err
			}
			dir, err := e.dumpVia(e.suite.Impl, e.RefStore.Dir, "", "generated", steps)
			if err != nil {
				return err
			}
			got := make([]stepOutput, len(steps))
			for i := range steps {
				if got[i], err = readStep(dir, i, "ordinal", e.suite.Impl.Name()+" generated API"); err != nil {
					return err
				}
			}
			return compareOutputs(steps, want, got)
		}},
		{"consume/reject-foreign-delta", "a delta that does not originate from the current state is refused", rejectForeignDelta},
		{"consume/reject-corrupt", "truncated and corrupt blobs are refused", rejectCorrupt},

		{"produce/published-blobs", "the same snapshots, deltas and reverse deltas are published for each cycle", func(e *Env) error {
			impl, err := e.needImpl()
			if err != nil {
				return err
			}
			if want, got := e.RefStore.Inventory(), impl.Inventory(); want != got {
				return fmt.Errorf("published blobs differ\nreference:\n%s\n%s:\n%s", indent(want), e.suite.Impl.Name(), indent(got))
			}
			return nil
		}},
		{"produce/snapshots-readable", "the reference loads every produced snapshot and sees what the implementation sees", func(e *Env) error {
			impl, err := e.needImpl()
			if err != nil {
				return err
			}
			return e.refReadsImpl(impl, impl.SnapshotSteps())
		}},
		{"produce/snapshots-equivalent", "each produced snapshot holds exactly the records the reference's snapshot holds", produceEquivalent},
		{"produce/shard-counts", "each produced snapshot splits every type into as many shards as the reference's does", produceShardCounts},
		{"produce/delta-chain", "produced forward deltas, applied by the reference, land on each produced snapshot and the right data", func(e *Env) error {
			return produceChain(e, false)
		}},
		{"produce/reverse-chain", "produced reverse deltas, applied by the reference, land on each produced snapshot and the right data", func(e *Env) error {
			return produceChain(e, true)
		}},

		{"produce/incremental", "the incremental producer, fed each cycle as mutations, publishes what the reference's incremental producer publishes", produceIncremental},

		{"mixed/impl-continues-reference", "the implementation restores a reference-produced state and continues the delta chain", func(e *Env) error {
			return mixedChain(e, e.suite.Ref, e.suite.Impl)
		}},
		{"mixed/reference-continues-impl", "the reference restores an implementation-produced state and continues the delta chain", func(e *Env) error {
			return mixedChain(e, e.suite.Impl, e.suite.Ref)
		}},
	}
}

// ObjectMapperChecks returns the checks that run once per suite run, over
// the Env of Suite.PrepareObjectMapper, reported under the scenario name
// ObjectMapperScenario.
func ObjectMapperChecks() []Check {
	return []Check{
		{"produce/object-mapper", "the same data model, defined as annotated Java classes and as the implementation's native types, publishes the same schemas, data and blobs through the two object mappers", produceObjectMapper},
	}
}

// produceObjectMapper compares what the two drivers' produce-mapped
// published: the reference reads both stores, and the logical dumps (each
// type's canonical schema line and every record) must be identical at
// every version, loaded from the snapshot and reached through the deltas,
// as must the blob inventory and each type's shard count.
func produceObjectMapper(e *Env) error {
	impl, err := e.needImpl()
	if err != nil {
		return err
	}
	var problems []string
	if want, got := e.RefStore.Inventory(), impl.Inventory(); want != got {
		problems = append(problems, fmt.Sprintf("published blobs differ\nreference:\n%s\n%s:\n%s", indent(want), e.suite.Impl.Name(), indent(got)))
	}
	if len(e.RefStore.Snapshots) < 3 {
		problems = append(problems, fmt.Sprintf("the reference published %d versions; produce-mapped must publish at least three", len(e.RefStore.Snapshots)))
	}
	for _, plan := range []struct {
		what  string
		steps func(*Store) []string
	}{{"snapshots", (*Store).SnapshotSteps}, {"delta chain", (*Store).ForwardSteps}} {
		steps := plan.steps(e.RefStore)
		want, err := e.outputs(side{e.suite.Ref, e.RefStore, "", steps}, "logical")
		if err != nil {
			return err
		}
		if err := requireSuccess(steps, want, "read its own blobs"); err != nil {
			return err
		}
		if implSteps := plan.steps(impl); strings.Join(implSteps, " ") != strings.Join(steps, " ") {
			problems = append(problems, fmt.Sprintf("%s: %s offers steps %v, the reference %v", plan.what, e.suite.Impl.Name(), implSteps, steps))
			continue
		}
		got, err := e.outputs(side{e.suite.Ref, impl, "", steps}, "logical")
		if err != nil {
			return err
		}
		for i := range got {
			got[i].label = e.suite.Impl.Name() + "'s blobs, read by " + e.suite.Ref.Name()
		}
		if err := compareOutputs(steps, want, got); err != nil {
			problems = append(problems, plan.what+": "+err.Error())
		}
	}
	shards := func(store *Store) ([]string, error) {
		steps := store.SnapshotSteps()
		dumps, err := e.outputs(side{e.suite.Ref, store, "", steps}, "ordinal")
		if err != nil {
			return nil, err
		}
		var out []string
		for i, step := range steps {
			for _, line := range strings.Split(string(dumps[i].dump), "\n") {
				if fields := strings.Fields(line); len(fields) == 6 && fields[0] == "type" {
					out = append(out, step+" "+fields[1]+" "+fields[5])
				}
			}
		}
		return out, nil
	}
	want, err := shards(e.RefStore)
	if err != nil {
		return err
	}
	got, err := shards(impl)
	if err != nil {
		return err
	}
	if a, b := strings.Join(want, "\n"), strings.Join(got, "\n"); a != b {
		problems = append(problems, fmt.Sprintf("shard counts differ\nreference:\n%s\n%s:\n%s", indent(a), e.suite.Impl.Name(), indent(b)))
	}
	return joinProblems(problems, 4, "comparisons")
}

func needChain(steps []string) []string {
	if len(steps) < 2 {
		return nil // no deltas published: nothing to apply
	}
	return steps
}

func indent(s string) string {
	return "  " + strings.ReplaceAll(s, "\n", "\n  ")
}

// refReadsImpl requires the reference to complete every step over the
// implementation's store, and both readers to agree on the result.
func (e *Env) refReadsImpl(store *Store, steps []string) error {
	if len(steps) == 0 {
		return fmt.Errorf("%s published nothing to read", e.suite.Impl.Name())
	}
	want, err := e.outputs(side{e.suite.Ref, store, "", steps}, "ordinal")
	if err != nil {
		return err
	}
	if err := requireSuccess(steps, want, "read the produced blob"); err != nil {
		return err
	}
	got, err := e.outputs(side{e.suite.Impl, store, "", steps}, "ordinal")
	if err != nil {
		return err
	}
	return compareOutputs(steps, want, got)
}

func consumeRefresh(e *Env) error {
	chain := e.RefStore.Chain()
	if len(chain) == 0 {
		return ErrNotApplicable
	}
	first, last := chain[0], chain[len(chain)-1]
	targets := []int64{first}
	if len(chain) > 1 {
		targets = append(targets, chain[1]) // one delta
	}
	if len(chain) > 2 {
		targets = append(targets, last, first, chain[len(chain)/2], last) // multi-hop up, down, up
	}
	steps := make([]string, len(targets))
	for i, v := range targets {
		steps[i] = fmt.Sprintf("refresh:%d", v)
	}
	return e.sameReaders(e.RefStore, "", steps, "ordinal")
}

func consumeFilter(e *Env) error {
	if len(e.Case.Filters) == 0 {
		return ErrNotApplicable
	}
	names := make([]string, 0, len(e.Case.Filters))
	for name := range e.Case.Filters {
		names = append(names, name)
	}
	sort.Strings(names)
	// A filtered consumer loads a snapshot and then follows deltas, so check
	// both the filtered load and the filtered chain.
	steps := e.RefStore.ForwardSteps()
	var problems []string
	for _, name := range names {
		path, err := e.writeJSON("filter-"+name+".json", map[string]any{"rules": e.Case.Filters[name]})
		if err != nil {
			return err
		}
		if err := e.sameReaders(e.RefStore, path, steps, "ordinal"); err != nil {
			problems = append(problems, fmt.Sprintf("filter %q: %v", name, err))
		}
	}
	return joinProblems(problems, len(names), "filters")
}

func consumeQuery(e *Env, name string, queries []Query) error {
	if len(queries) == 0 {
		return ErrNotApplicable
	}
	path, err := e.writeJSON(name+".json", map[string]any{"queries": queries})
	if err != nil {
		return err
	}
	var problems []string
	skipped := 0
	// Index a freshly loaded state and a state reached through deltas.
	plans := [][]string{e.RefStore.SnapshotSteps()[len(e.RefStore.Snapshots)-1:], e.RefStore.ForwardSteps()}
	for i, steps := range plans {
		outputs := make([]stepOutput, 2)
		for j, d := range []Driver{e.suite.Ref, e.suite.Impl} {
			out := filepath.Join(e.dir, name, fmt.Sprintf("%s-%d.txt", d.Name(), i))
			if err := os.MkdirAll(filepath.Dir(out), 0o755); err != nil {
				return err
			}
			outputs[j].label = d.Name()
			args := append([]string{"query", "--blobs", e.RefStore.Dir, "--queries", path, "--out", out}, steps...)
			if err := e.suite.run(d, args...); err != nil {
				outputs[j].err = err.Error()
				continue
			}
			if outputs[j].dump, err = os.ReadFile(out); err != nil {
				return err
			}
		}
		if outputs[0].err != "" {
			// For example a state reached by delta from before a data model
			// change does not have the fields the probes name.
			skipped++
			continue
		}
		if err := compareStep(outputs[0], outputs[1]); err != nil {
			problems = append(problems, fmt.Sprintf("after %s: %v", strings.Join(steps, " "), err))
		}
	}
	if skipped == len(plans) {
		return fmt.Errorf("%w: the reference cannot answer these probes on any state", ErrNotApplicable)
	}
	return joinProblems(problems, len(plans)-skipped, "states")
}

func rejectForeignDelta(e *Env) error {
	chain := e.RefStore.Chain()
	if len(chain) < 3 {
		return ErrNotApplicable
	}
	// Skip the first delta: the second one originates from a different state.
	steps := []string{fmt.Sprintf("snapshot:%d", chain[0]), fmt.Sprintf("delta:%d-%d", chain[1], chain[2])}
	want, err := e.outputs(side{e.suite.Ref, e.RefStore, "", steps}, "ordinal")
	if err != nil {
		return err
	}
	if want[1].err == "" {
		return fmt.Errorf("reference unexpectedly accepted a foreign delta; the check is invalid")
	}
	return e.sameReaders(e.RefStore, "", steps, "ordinal")
}

func rejectCorrupt(e *Env) error {
	if len(e.RefStore.Snapshots) == 0 {
		return ErrNotApplicable
	}
	version := e.RefStore.Snapshots[len(e.RefStore.Snapshots)-1]
	name := fmt.Sprintf("snapshot-%d", version)
	good, err := os.ReadFile(filepath.Join(e.RefStore.Dir, name))
	if err != nil {
		return err
	}
	garbage := make([]byte, 4096)
	for i := range garbage {
		garbage[i] = byte(i*131 + 7)
	}
	variants := []struct {
		name string
		data []byte
	}{
		{"truncated to 60%", good[:len(good)*6/10]},
		{"truncated to 8 bytes", good[:8]},
		{"empty file", nil},
		{"not a hollow blob", garbage},
	}
	steps := []string{fmt.Sprintf("snapshot:%d", version)}
	var problems []string
	for i, v := range variants {
		dir := filepath.Join(e.dir, "corrupt", fmt.Sprint(i))
		if err := os.MkdirAll(dir, 0o755); err != nil {
			return err
		}
		if err := os.WriteFile(filepath.Join(dir, name), v.data, 0o644); err != nil {
			return err
		}
		store := &Store{Dir: dir}
		want, err := e.outputs(side{e.suite.Ref, store, "", steps}, "ordinal")
		if err != nil {
			return err
		}
		if want[0].err == "" {
			continue // the reference tolerates this corruption; nothing to assert
		}
		if err := e.sameReaders(store, "", steps, "ordinal"); err != nil {
			problems = append(problems, fmt.Sprintf("%s: %v", v.name, err))
		}
	}
	return joinProblems(problems, len(variants), "corruptions")
}

func produceEquivalent(e *Env) error {
	impl, err := e.needImpl()
	if err != nil {
		return err
	}
	have := map[int64]int{}
	for i, v := range impl.Snapshots {
		have[v] = i
	}
	steps := impl.SnapshotSteps()
	var got []stepOutput
	if len(steps) > 0 {
		if got, err = e.outputs(side{e.suite.Ref, impl, "", steps}, "logical"); err != nil {
			return err
		}
	}
	var problems []string
	for _, version := range e.RefStore.Snapshots {
		i, ok := have[version]
		if !ok {
			problems = append(problems, fmt.Sprintf("version %d: %s published no snapshot", version, e.suite.Impl.Name()))
			continue
		}
		want, err := e.refLogical(version)
		if err != nil {
			return err
		}
		got[i].label = e.suite.Impl.Name() + " snapshot"
		if err := compareStep(want, got[i]); err != nil {
			problems = append(problems, fmt.Sprintf("version %d: %v", version, err))
		}
	}
	return joinProblems(problems, len(e.RefStore.Snapshots), "versions")
}

// produceChain walks the implementation's delta chain with the reference
// reader. At every version the state must equal the implementation's own
// snapshot of that version (Hollow's delta/snapshot integrity invariant) and
// must hold the records the reference produced for that version.
func produceChain(e *Env, reverse bool) error {
	impl, err := e.needImpl()
	if err != nil {
		return err
	}
	refChain := e.RefStore.Chain()
	if len(refChain) < 2 {
		return ErrNotApplicable
	}
	chain := impl.Chain()
	if fmt.Sprint(chain) != fmt.Sprint(refChain) {
		return fmt.Errorf("%s published a delta chain over versions %v; the reference's covers %v", e.suite.Impl.Name(), chain, refChain)
	}
	steps := impl.ForwardSteps()
	versions := chain
	if reverse {
		steps = impl.ReverseSteps()
		versions = make([]int64, len(chain))
		for i, v := range chain {
			versions[len(chain)-1-i] = v
		}
		if len(impl.Reverse) != len(chain)-1 {
			return fmt.Errorf("%s published %d reverse deltas for a chain of %d versions", e.suite.Impl.Name(), len(impl.Reverse), len(chain))
		}
	}
	walked, err := e.outputs(side{e.suite.Ref, impl, "", steps}, "ordinal")
	if err != nil {
		return err
	}
	if err := requireSuccess(steps, walked, "apply the produced blob"); err != nil {
		return err
	}
	walkedLogical, err := e.outputs(side{e.suite.Ref, impl, "", steps}, "logical")
	if err != nil {
		return err
	}
	// Ground truth: the reference walking its own chain the same way. (A
	// state reached by delta keeps the data model it was loaded with, so
	// across a model change it is not the snapshot of that version.)
	refSteps := e.RefStore.ForwardSteps()
	if reverse {
		refSteps = e.RefStore.ReverseSteps()
	}
	refWalk, err := e.outputs(side{e.suite.Ref, e.RefStore, "", refSteps}, "logical")
	if err != nil {
		return err
	}
	snapshotSteps := impl.SnapshotSteps()
	snapshots, err := e.outputs(side{e.suite.Ref, impl, "", snapshotSteps}, "ordinal")
	if err != nil {
		return err
	}
	snapshotIndex := map[int64]int{}
	for i, v := range impl.Snapshots {
		snapshotIndex[v] = i
	}
	var problems []string
	for i, version := range versions {
		// Delta/snapshot integrity holds while the data model is the one the
		// walk started with.
		if j, ok := snapshotIndex[version]; ok && e.sameModel(versions[0], version) {
			// Blob header tags describe the blob, not the data, so a state
			// reached by delta may carry different tags than the snapshot.
			want := stepOutput{label: "produced snapshot", dump: stripLines(snapshots[j].dump, "tag ")}
			got := stepOutput{label: "delta-applied state", dump: stripLines(walked[i].dump, "tag ")}
			if err := compareStep(want, got); err != nil {
				problems = append(problems, fmt.Sprintf("version %d (%s): %v", version, steps[i], err))
				continue
			}
		}
		if e.leftovers(versions[0], version, reverse) {
			continue
		}
		want := refWalk[i]
		want.label = "reference chain"
		walkedLogical[i].label = "delta-applied state"
		if err := compareStep(want, walkedLogical[i]); err != nil {
			problems = append(problems, fmt.Sprintf("version %d (%s): %v", version, steps[i], err))
		}
	}
	// After a data model change, also follow the chain from the first
	// snapshot of each later model, so its deltas are checked on a state
	// that has that model.
	if !reverse {
		for i := 1; i < len(chain); i++ {
			if e.sameModel(chain[i-1], chain[i]) {
				continue
			}
			tail := []string{fmt.Sprintf("snapshot:%d", chain[i])}
			for j := i + 1; j < len(chain); j++ {
				tail = append(tail, fmt.Sprintf("delta:%d-%d", chain[j-1], chain[j]))
			}
			want, err := e.outputs(side{e.suite.Ref, e.RefStore, "", tail}, "logical")
			if err != nil {
				return err
			}
			got, err := e.outputs(side{e.suite.Ref, impl, "", tail}, "logical")
			if err != nil {
				return err
			}
			if err := requireSuccess(tail, got, "apply the produced blob"); err != nil {
				return err
			}
			for j := range tail {
				if e.leftovers(chain[i], chain[i+j], false) {
					continue
				}
				want[j].label, got[j].label = "reference chain", "delta-applied state"
				if err := compareStep(want[j], got[j]); err != nil {
					problems = append(problems, fmt.Sprintf("version %d, from snapshot %d (%s): %v", chain[i+j], chain[i], tail[j], err))
				}
			}
		}
	}
	return joinProblems(problems, len(versions), "versions")
}

// mixedChain has `first` produce the first half of the scenario's cycles and
// `second` restore from that state and produce the rest, into one store.
// Both the reference and the implementation must then be able to follow the
// whole chain and see the reference's data at every version.
func mixedChain(e *Env, first, second Driver) error {
	cycles := len(e.Case.Scenario.Cycles)
	if cycles < 2 || len(e.RefStore.Chain()) < 2 {
		return ErrNotApplicable
	}
	split := cycles / 2
	// A data model change is handed over too, provided it falls exactly
	// where one producer hands the chain to the other.
	for _, seg := range e.Case.Scenario.Segments() {
		if seg[0] != 0 && seg[0] != split {
			return ErrNotApplicable
		}
	}
	if err := e.referenceCanContinue(split); err != nil {
		return err
	}
	dir := filepath.Join(e.dir, "mixed-"+first.Name()+"-then-"+second.Name())
	if err := os.RemoveAll(dir); err != nil {
		return err
	}
	if err := e.suite.run(first, "produce", "--scenario", e.scenarioPath, "--out", dir, "--to-cycle", fmt.Sprint(split)); err != nil {
		return fmt.Errorf("%s could not produce the first %d cycles: %w", first.Name(), split, err)
	}
	store, err := ListStore(dir)
	if err != nil {
		return err
	}
	if len(store.Snapshots) == 0 {
		return fmt.Errorf("%s published no snapshot to restore from", first.Name())
	}
	restoreFrom := store.Snapshots[len(store.Snapshots)-1]
	if err := e.suite.run(second, "produce", "--scenario", e.scenarioPath, "--out", dir,
		"--from-cycle", fmt.Sprint(split), "--restore-version", fmt.Sprint(restoreFrom)); err != nil {
		return fmt.Errorf("%s could not restore version %d produced by %s and continue: %w", second.Name(), restoreFrom, first.Name(), err)
	}
	if store, err = ListStore(dir); err != nil {
		return err
	}
	chain, refChain := store.Chain(), e.RefStore.Chain()
	if fmt.Sprint(chain) != fmt.Sprint(refChain) {
		return fmt.Errorf("the mixed delta chain covers versions %v; the reference's covers %v", chain, refChain)
	}
	steps := store.ForwardSteps()
	// Ground truth: the reference following its own chain.
	refWalk, err := e.outputs(side{e.suite.Ref, e.RefStore, "", e.RefStore.ForwardSteps()}, "logical")
	if err != nil {
		return err
	}
	var problems []string
	for _, reader := range []Driver{e.suite.Ref, e.suite.Impl} {
		outs, err := e.outputs(side{reader, store, "", steps}, "logical")
		if err != nil {
			return err
		}
		for i, version := range chain {
			if e.leftovers(chain[0], version, false) {
				continue
			}
			want := refWalk[i]
			want.label = "reference chain"
			outs[i].label = reader.Name() + " following the mixed chain"
			if err := compareStep(want, outs[i]); err != nil {
				problems = append(problems, fmt.Sprintf("version %d (%s): %v", version, steps[i], err))
			}
		}
	}
	return joinProblems(problems, 2*len(chain), "reads")
}

// referenceCanContinue is the control for the mixed-chain checks: the
// reference must be able to restore its own state and continue the chain.
// Where it cannot (upstream Hollow fails its integrity check after restoring
// a state that holds NaN floats, for one), handing the chain between
// implementations is not a meaningful test.
func (e *Env) referenceCanContinue(split int) error {
	if e.control == nil {
		dir := filepath.Join(e.dir, "mixed-control")
		ref := e.suite.Ref
		err := e.suite.run(ref, "produce", "--scenario", e.scenarioPath, "--out", dir, "--to-cycle", fmt.Sprint(split))
		if err == nil {
			var store *Store
			if store, err = ListStore(dir); err == nil && len(store.Snapshots) > 0 {
				err = e.suite.run(ref, "produce", "--scenario", e.scenarioPath, "--out", dir,
					"--from-cycle", fmt.Sprint(split), "--restore-version", fmt.Sprint(store.Snapshots[len(store.Snapshots)-1]))
			}
		}
		e.control = &err
	}
	if *e.control != nil {
		return fmt.Errorf("%w: the reference cannot restore and continue its own chain here: %s", ErrNotApplicable, head((*e.control).Error(), 1))
	}
	return nil
}

// produceIncremental feeds the scenario to both incremental producers as
// mutations (the records added, changed and removed since the previous
// cycle) and requires the implementation's chain to hold, at every version,
// what the reference's incremental chain holds. The reference here is Java's
// incremental producer rather than its regular one, because the two differ
// by design in which unreferenced records they keep.
func produceIncremental(e *Env) error {
	produce := func(d Driver) (*Store, error) {
		dir := filepath.Join(e.dir, "incremental-"+d.Name())
		if err := os.RemoveAll(dir); err != nil {
			return nil, err
		}
		if err := e.produce(d, dir, "--incremental", "true"); err != nil {
			return nil, err
		}
		return ListStore(dir)
	}
	ref, err := produce(e.suite.Ref)
	if err != nil {
		return fmt.Errorf("%w: the reference cannot produce this scenario incrementally: %s", ErrNotApplicable, head(err.Error(), 1))
	}
	impl, err := produce(e.suite.Impl)
	if err != nil {
		return fmt.Errorf("%s could not produce the scenario incrementally: %w", e.suite.Impl.Name(), err)
	}
	if want, got := ref.Inventory(), impl.Inventory(); want != got {
		return fmt.Errorf("published blobs differ\nreference:\n%s\n%s:\n%s", indent(want), e.suite.Impl.Name(), indent(got))
	}
	var problems []string
	total := 0
	// Compare both every snapshot and every state reached through deltas.
	for _, plan := range []struct {
		what  string
		steps func(*Store) []string
	}{{"snapshot", (*Store).SnapshotSteps}, {"delta chain", (*Store).ForwardSteps}} {
		steps := plan.steps(ref)
		if len(steps) == 0 {
			continue
		}
		versions := ref.Snapshots
		if plan.what == "delta chain" {
			versions = ref.Chain()
		}
		want, err := e.outputs(side{e.suite.Ref, ref, "", steps}, "logical")
		if err != nil {
			return err
		}
		got, err := e.outputs(side{e.suite.Ref, impl, "", steps}, "logical")
		if err != nil {
			return err
		}
		if err := requireSuccess(steps, got, "read the incrementally produced blob"); err != nil {
			return err
		}
		for i := range steps {
			if plan.what == "delta chain" && e.leftovers(versions[0], versions[i], false) {
				continue
			}
			total++
			want[i].label, got[i].label = "reference incremental state", e.suite.Impl.Name()+" incremental state"
			if err := compareStep(want[i], got[i]); err != nil {
				problems = append(problems, fmt.Sprintf("%s step %d (%s): %v", plan.what, i, steps[i], err))
			}
		}
	}
	return joinProblems(problems, total, "states")
}

// produceShardCounts compares how many shards each type has in each produced
// snapshot. The shard count decides how much memory a consumer needs to apply
// a delta (one shard is copied at a time), so a producer that sizes or
// reshards types differently from the reference changes its consumers'
// footprint even though the data is the same.
func produceShardCounts(e *Env) error {
	impl, err := e.needImpl()
	if err != nil {
		return err
	}
	shards := func(store *Store) (map[int64]string, error) {
		steps := store.SnapshotSteps()
		out := map[int64]string{}
		if len(steps) == 0 {
			return out, nil
		}
		dumps, err := e.outputs(side{e.suite.Ref, store, "", steps}, "ordinal")
		if err != nil {
			return nil, err
		}
		for i, version := range store.Snapshots {
			var lines []string
			for _, line := range strings.Split(string(dumps[i].dump), "\n") {
				if fields := strings.Fields(line); len(fields) == 6 && fields[0] == "type" {
					lines = append(lines, fields[1]+" "+fields[5])
				}
			}
			out[version] = strings.Join(lines, "\n")
		}
		return out, nil
	}
	want, err := shards(e.RefStore)
	if err != nil {
		return err
	}
	got, err := shards(impl)
	if err != nil {
		return err
	}
	var problems []string
	for _, version := range e.RefStore.Snapshots {
		if got[version] == "" {
			problems = append(problems, fmt.Sprintf("version %d: %s published no readable snapshot", version, e.suite.Impl.Name()))
			continue
		}
		if want[version] != got[version] {
			a, b := strings.Split(want[version], "\n"), strings.Split(got[version], "\n")
			var diffs []string
			for i := 0; i < min(len(a), len(b)); i++ {
				if a[i] != b[i] {
					diffs = append(diffs, fmt.Sprintf("reference %s, %s %s", a[i], e.suite.Impl.Name(), strings.TrimPrefix(b[i], strings.Fields(a[i])[0]+" ")))
				}
			}
			problems = append(problems, fmt.Sprintf("version %d: %s", version, strings.Join(diffs, "; ")))
		}
	}
	return joinProblems(problems, len(e.RefStore.Snapshots), "versions")
}
