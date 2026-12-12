// SPDX-License-Identifier: Apache-2.0

package parity

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/shadow-technologies/hollow-native/go/parity/scenario"
)

// Case is one scenario plus the optional filter and index-query probes that
// go with it.
type Case struct {
	Scenario *scenario.Scenario
	// Filters maps a filter name to its ordered rule list.
	Filters map[string][]FilterRule
	Queries []Query
	// HashKeyLookups are the "setFind" / "mapFind" probes.
	HashKeyLookups []Query
	// ModelShrinks says which way a scenario's data model changes, when it
	// does: fields disappear part way (true) or appear (false). A consumer
	// that follows deltas into a model with fewer fields than it was loaded
	// with (forward across a shrink, or backward across a growth) keeps the
	// extra fields, holding whatever the record that last used each ordinal
	// had. Those leftovers depend on ordinal assignment, which producers
	// are free to do differently, so they are not compared between
	// producers. Both readers see the same leftovers in the same blobs,
	// which the consume checks do compare.
	ModelShrinks bool
}

// FilterRule is one type-filter rule, mirroring Hollow's TypeFilter builder:
// Op is includeAll, excludeAll, include, includeRecursive, exclude or
// excludeRecursive; Field narrows a rule to one field of Type.
type FilterRule struct {
	Op    string `json:"op"`
	Type  string `json:"type,omitempty"`
	Field string `json:"field,omitempty"`
}

// Query is one lookup probe, asked for every key tuple in Keys: a
// primary-key style index lookup (Kind "primaryKey", Fields), a hash index
// lookup (Kind "hash", Select and Match), or a lookup by hash key inside
// every set or map of a type (Kind "setFind" / "mapFind").
type Query struct {
	Kind   string   `json:"kind"`
	Type   string   `json:"type"`
	Fields []string `json:"fields,omitempty"`
	Select string   `json:"select"`
	Match  []string `json:"match,omitempty"`
	Keys   [][]any  `json:"keys"`
}

// Suite compares an implementation under test against the reference.
type Suite struct {
	Ref  Driver
	Impl Driver
	// WorkDir receives every scenario's blobs and dumps.
	WorkDir string
	// CommandTimeout bounds each driver command (default two minutes).
	CommandTimeout time.Duration
}

// ErrNotApplicable is returned by a check that the scenario cannot exercise.
var ErrNotApplicable = errors.New("not applicable to this scenario")

// Check is one parity assertion over a prepared scenario.
type Check struct {
	Name string
	// What states the behaviour being asserted, for reports.
	What string
	Run  func(e *Env) error
}

// Env is a scenario prepared for checking: produced once by the reference
// and once by the implementation under test.
type Env struct {
	suite        *Suite
	Case         Case
	dir          string
	scenarioPath string
	// RefStore holds the reference's blobs; ImplStore the implementation's
	// (nil, with ImplProduceErr set, when it could not produce).
	RefStore       *Store
	ImplStore      *Store
	ImplProduceErr error
	dumps          map[string]dumpResult
	// control caches whether the reference can restore and continue its own
	// chain for this scenario (nil until first asked).
	control *error
}

type dumpResult struct {
	dir string
	err error
}

// Prepare produces the scenario with both drivers. An error means the
// reference itself could not produce it, i.e. the scenario is invalid.
func (s *Suite) Prepare(c Case) (*Env, error) {
	e := &Env{suite: s, Case: c, dir: filepath.Join(s.WorkDir, c.Scenario.Name), dumps: map[string]dumpResult{}}
	var err error
	if e.scenarioPath, err = c.Scenario.Save(filepath.Join(e.dir, "scenario")); err != nil {
		return nil, err
	}
	refDir := filepath.Join(e.dir, "blobs-"+s.Ref.Name())
	if err := e.produce(s.Ref, refDir); err != nil {
		return nil, fmt.Errorf("reference could not produce scenario %s: %w", c.Scenario.Name, err)
	}
	if e.RefStore, err = ListStore(refDir); err != nil {
		return nil, err
	}
	implDir := filepath.Join(e.dir, "blobs-"+s.Impl.Name()+"-impl")
	if err := e.produce(s.Impl, implDir); err != nil {
		e.ImplProduceErr = err
	} else if e.ImplStore, err = ListStore(implDir); err != nil {
		return nil, err
	}
	return e, nil
}

// ObjectMapperScenario names the pseudo-scenario under which the checks of
// ObjectMapperChecks run and are reported: they run once per suite run,
// over the fixed data model of the produce-mapped command, not per scenario.
const ObjectMapperScenario = "object-mapper"

// PrepareObjectMapper has both drivers run produce-mapped, which publishes
// a fixed data model built in code from annotated classes (Java) and the
// implementation's native types, and returns the result for
// ObjectMapperChecks. An error means the reference itself failed.
func (s *Suite) PrepareObjectMapper() (*Env, error) {
	e := &Env{suite: s, Case: Case{Scenario: &scenario.Scenario{Name: ObjectMapperScenario}},
		dir: filepath.Join(s.WorkDir, ObjectMapperScenario), dumps: map[string]dumpResult{}}
	refDir := filepath.Join(e.dir, "blobs-"+s.Ref.Name())
	if err := s.run(s.Ref, "produce-mapped", "--out", refDir); err != nil {
		return nil, fmt.Errorf("reference could not run produce-mapped: %w", err)
	}
	var err error
	if e.RefStore, err = ListStore(refDir); err != nil {
		return nil, err
	}
	implDir := filepath.Join(e.dir, "blobs-"+s.Impl.Name()+"-impl")
	if err := s.run(s.Impl, "produce-mapped", "--out", implDir); err != nil {
		e.ImplProduceErr = err
	} else if e.ImplStore, err = ListStore(implDir); err != nil {
		return nil, err
	}
	return e, nil
}

// produce has a driver produce the whole scenario into out. Where the data
// model changes between cycles, each stretch with one model is a separate
// produce command that restores the state the previous one published, the
// way a redeployed producer does.
func (e *Env) produce(d Driver, out string, extra ...string) error {
	segments := e.Case.Scenario.Segments()
	for i, seg := range segments {
		args := append([]string{"produce", "--scenario", e.scenarioPath, "--out", out}, extra...)
		if len(segments) > 1 {
			args = append(args, "--from-cycle", fmt.Sprint(seg[0]), "--to-cycle", fmt.Sprint(seg[1]))
		}
		if i > 0 {
			store, err := ListStore(out)
			if err != nil {
				return err
			}
			if n := len(store.Snapshots); n > 0 {
				args = append(args, "--restore-version", fmt.Sprint(store.Snapshots[n-1]))
			}
		}
		if err := e.suite.run(d, args...); err != nil {
			if i > 0 {
				return fmt.Errorf("after the data model change at cycle %d: %w", seg[0], err)
			}
			return err
		}
	}
	return nil
}

// run executes a driver command under the suite's timeout. A driver that
// implements TimeoutDriver (ExecDriver does) has the command stopped when
// the timeout expires; for any other the suite only stops waiting, and the
// command keeps running.
func (s *Suite) run(d Driver, args ...string) error {
	timeout := s.CommandTimeout
	if timeout == 0 {
		timeout = 2 * time.Minute
	}
	done := make(chan error, 1)
	wait := timeout
	if td, ok := d.(TimeoutDriver); ok {
		go func() { done <- td.RunTimeout(timeout, args...) }()
		// The driver reports the hang itself once the command is killed;
		// the margin covers the kill and the reading of its output.
		wait += killWaitDelay + time.Second
	} else {
		go func() { done <- d.Run(args...) }()
	}
	select {
	case err := <-done:
		return err
	case <-time.After(wait):
		return fmt.Errorf("%s %s: no result after %s (hang)", d.Name(), args[0], timeout)
	}
}

// dump runs (or reuses) a driver's dump of the given steps over a store.
func (e *Env) dump(d Driver, store, filter string, steps []string) (string, error) {
	return e.dumpVia(d, store, filter, "", steps)
}

// dumpVia is dump with a choice of read API: "" for the implementation's
// generic API, "generated" for its generated typed API.
func (e *Env) dumpVia(d Driver, store, filter, api string, steps []string) (string, error) {
	key := strings.Join(append([]string{d.Name(), store, filter, api}, steps...), "\x00")
	if r, ok := e.dumps[key]; ok {
		return r.dir, r.err
	}
	sum := sha256.Sum256([]byte(key))
	out := filepath.Join(e.dir, "dumps", d.Name()+"-"+hex.EncodeToString(sum[:6]))
	args := []string{"dump", "--blobs", store, "--out", out}
	if filter != "" {
		args = append(args, "--filter", filter)
	}
	if api != "" {
		args = append(args, "--api", api, "--mode", "ordinal")
	}
	err := e.suite.run(d, append(args, steps...)...)
	e.dumps[key] = dumpResult{out, err}
	return out, err
}

// side names one participant of a comparison: which driver read which store.
type side struct {
	driver Driver
	store  *Store
	filter string
	steps  []string
}

func (e *Env) outputs(s side, kind string) ([]stepOutput, error) {
	dir, err := e.dump(s.driver, s.store.Dir, s.filter, s.steps)
	if err != nil {
		return nil, err
	}
	label := s.driver.Name()
	out := make([]stepOutput, len(s.steps))
	for i := range s.steps {
		if out[i], err = readStep(dir, i, kind, label); err != nil {
			return nil, err
		}
	}
	return out, nil
}

// requireSuccess fails when the reference could not complete a step that it
// is expected to handle (such as reading the implementation's blobs).
func requireSuccess(steps []string, outs []stepOutput, what string) error {
	for i, o := range outs {
		if o.err != "" {
			return fmt.Errorf("step %d (%s): %s could not %s: %s", i, steps[i], o.label, what, head(o.err, 6))
		}
		if o.ended {
			return fmt.Errorf("step %d (%s): %s never ran it (an earlier step failed)", i, steps[i], o.label)
		}
	}
	return nil
}

// compareOutputs compares step outputs pairwise and reports every step that
// disagrees (capped, so one systematic bug stays readable).
func compareOutputs(steps []string, want, got []stepOutput) error {
	var problems []string
	for i := range steps {
		if err := compareStep(want[i], got[i]); err != nil {
			problems = append(problems, fmt.Sprintf("step %d (%s): %v", i, steps[i], err))
		}
	}
	return joinProblems(problems, len(steps), "steps")
}

func joinProblems(problems []string, total int, unit string) error {
	if len(problems) == 0 {
		return nil
	}
	const limit = 3
	msg := fmt.Sprintf("%d of %d %s failed\n", len(problems), total, unit)
	if len(problems) > limit {
		msg += strings.Join(problems[:limit], "\n") + fmt.Sprintf("\n... and %d more", len(problems)-limit)
	} else {
		msg += strings.Join(problems, "\n")
	}
	return errors.New(msg)
}

// sameReaders asserts that the reference and the implementation see the same
// thing when they run the same steps over the same store.
func (e *Env) sameReaders(store *Store, filter string, steps []string, kind string) error {
	if len(steps) == 0 {
		return ErrNotApplicable
	}
	want, err := e.outputs(side{e.suite.Ref, store, filter, steps}, kind)
	if err != nil {
		return err
	}
	got, err := e.outputs(side{e.suite.Impl, store, filter, steps}, kind)
	if err != nil {
		return err
	}
	return compareOutputs(steps, want, got)
}

// writeJSON writes v as a JSON file under the scenario's work directory.
func (e *Env) writeJSON(name string, v any) (string, error) {
	data, err := json.MarshalIndent(v, "", "  ")
	if err != nil {
		return "", err
	}
	path := filepath.Join(e.dir, "inputs", name)
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		return "", err
	}
	return path, os.WriteFile(path, data, 0o644)
}

// needImpl returns the implementation's store, or why it does not exist.
func (e *Env) needImpl() (*Store, error) {
	if e.ImplProduceErr != nil {
		return nil, fmt.Errorf("%s could not produce the scenario: %w", e.suite.Impl.Name(), e.ImplProduceErr)
	}
	return e.ImplStore, nil
}

// sameModel reports whether two versions were produced under the same data
// model.
func (e *Env) sameModel(a, b int64) bool {
	segment := func(version int64) int {
		for i, seg := range e.Case.Scenario.Segments() {
			for c := seg[0]; c < seg[1]; c++ {
				if e.Case.Scenario.Cycles[c].Version == version {
					return i
				}
			}
		}
		return -1
	}
	return segment(a) == segment(b)
}

// leftovers reports whether a state reached at version by following deltas
// (reverse deltas when reverse) from a snapshot at start holds
// ordinal-dependent leftovers of fields its current data model no longer has
// (see Case.ModelShrinks), which makes it incomparable between two producers.
func (e *Env) leftovers(start, version int64, reverse bool) bool {
	return !e.sameModel(start, version) && e.Case.ModelShrinks != reverse
}

// refLogical returns the reference's logical view of its own snapshot for a
// version: the ground truth for what that state must contain.
func (e *Env) refLogical(version int64) (stepOutput, error) {
	steps := e.RefStore.SnapshotSteps()
	outs, err := e.outputs(side{e.suite.Ref, e.RefStore, "", steps}, "logical")
	if err != nil {
		return stepOutput{}, err
	}
	for i, v := range e.RefStore.Snapshots {
		if v == version {
			outs[i].label = "reference state"
			return outs[i], nil
		}
	}
	return stepOutput{}, fmt.Errorf("reference published no snapshot for version %d", version)
}
