// SPDX-License-Identifier: Apache-2.0

package parity_test

import (
	"errors"
	"flag"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/parity"
	"github.com/shadow-technologies/hollow-native/go/parity/godriver"
)

var (
	flagStrict  = flag.Bool("parity.strict", false, "treat acknowledged gaps (parity/known-gaps) as failures")
	flagRandom  = flag.Int("parity.random", 6, "number of randomly generated data models to test")
	flagSeed    = flag.Uint64("parity.seed", 1, "base seed for generated scenarios")
	flagKeep    = flag.String("parity.workdir", "", "keep scenarios, blobs and dumps in this directory instead of a temp dir")
	flagImpl    = flag.String("parity.impl", "go", `implementation under test: "go", "java" (suite self-check), or "name=command ..." for an external driver`)
	flagVerbose = flag.Bool("parity.show-gaps", false, "log the difference behind every acknowledged gap")
)

// TestParity runs the full parity matrix: every scenario, produced by both
// the Java reference and the implementation under test, through every check.
//
// The Java toolchain and the Hollow submodule are required; without them the
// test is skipped unless HOLLOW_PARITY_REQUIRE_JAVA is set (as CI does).
func TestParity(t *testing.T) {
	root, err := parity.RepoRoot()
	if err != nil {
		t.Fatal(err)
	}
	ref, err := parity.StartJavaDriver(root)
	if err != nil {
		if errors.Is(err, parity.ErrNoJava) && os.Getenv("HOLLOW_PARITY_REQUIRE_JAVA") == "" {
			t.Skipf("skipping parity suite: %v", err)
		}
		t.Fatal(err)
	}
	defer ref.Close()

	impl := implDriver(t, root)
	defer impl.Close()

	work := *flagKeep
	if work == "" {
		work = t.TempDir()
	} else if err := os.RemoveAll(work); err != nil {
		t.Fatal(err)
	}
	suite := &parity.Suite{Ref: ref, Impl: impl, WorkDir: work}
	gaps, err := parity.LoadGaps(filepath.Join(root, "parity", "known-gaps", impl.Name()+".txt"))
	if err != nil {
		t.Fatal(err)
	}
	cases, err := parity.DefaultCases(filepath.Join(root, "parity", "scenarios"), *flagRandom, *flagSeed)
	if err != nil {
		t.Fatal(err)
	}
	checks := parity.Checks()
	report := &parity.Report{Impl: impl.Name()}

	for _, c := range cases {
		t.Run(c.Scenario.Name, func(t *testing.T) {
			env, err := suite.Prepare(c)
			if err != nil {
				t.Fatal(err)
			}
			// Checks are named group/name; run each group as one subtest so
			// `-run TestParity/<scenario>/consume/refresh` selects as written.
			for i := 0; i < len(checks); {
				group, _, _ := strings.Cut(checks[i].Name, "/")
				j := i
				for j < len(checks) && strings.HasPrefix(checks[j].Name, group+"/") {
					j++
				}
				members := checks[i:j]
				t.Run(group, func(t *testing.T) {
					for _, check := range members {
						t.Run(strings.TrimPrefix(check.Name, group+"/"), func(t *testing.T) {
							runCheck(t, env, check, gaps, report)
						})
					}
				})
				i = j
			}
		})
	}

	// Checks that run once per suite run, over the fixed data model the
	// drivers define in code (annotated classes, structs).
	mapperChecks := parity.ObjectMapperChecks()
	t.Run(parity.ObjectMapperScenario, func(t *testing.T) {
		env, err := suite.PrepareObjectMapper()
		if err != nil {
			t.Fatal(err)
		}
		for _, check := range mapperChecks {
			group, name, _ := strings.Cut(check.Name, "/")
			t.Run(group, func(t *testing.T) {
				t.Run(name, func(t *testing.T) {
					runCheck(t, env, check, gaps, report)
				})
			})
		}
	})

	// Incompatible changes cannot go through Prepare as ordinary cycles.
	// Both producers first publish a valid version and then try each change.
	collection := parity.CollectionEvolutionCase()
	collectionCheck := parity.CollectionEvolutionCheck()
	t.Run(collection.Scenario.Name, func(t *testing.T) {
		env, err := suite.Prepare(collection)
		if err != nil {
			t.Fatal(err)
		}
		t.Run(collectionCheck.Name, func(t *testing.T) {
			runCheck(t, env, collectionCheck, gaps, report)
		})
	})

	// The ratchet: an entry is only allowed while something it covers fails.
	// It only applies to complete runs; a -run filter leaves entries unused.
	if !t.Failed() && !filtered() {
		for _, stale := range gaps.Stale() {
			t.Errorf("%s:%d: every check matching %q now passes; delete this entry", gaps.Path, stale.Line, stale.Pattern)
		}
	}
	reportDir := filepath.Join(root, "parity", "build", "report")
	if err := report.Write(reportDir, append(append(checks, mapperChecks...), collectionCheck)); err != nil {
		t.Errorf("write report: %v", err)
	}
	t.Logf("parity report: %s", filepath.Join(reportDir, impl.Name()+".md"))
}

func runCheck(t *testing.T, env *parity.Env, check parity.Check, gaps *parity.Gaps, report *parity.Report) {
	res := parity.Result{Scenario: env.Case.Scenario.Name, Check: check.Name, Status: parity.Pass}
	err := check.Run(env)
	if errors.Is(err, parity.ErrNotApplicable) {
		res.Status, res.Detail = parity.NotApplicable, err.Error()
		report.Add(res)
		t.Skip(err)
	}
	gap := gaps.Match(res.Scenario, res.Check, err != nil)
	if err != nil {
		res.Detail = err.Error()
		switch {
		case gap != nil && !*flagStrict:
			res.Status, res.Reason = parity.KnownGap, gap.Reason
			if *flagVerbose {
				t.Logf("known gap (%s):\n%v", gap.Reason, err)
			}
		case gap != nil:
			res.Status, res.Reason = parity.Fail, gap.Reason
			t.Errorf("%s (acknowledged gap: %s)\n%v", check.What, gap.Reason, err)
		default:
			res.Status = parity.Fail
			t.Errorf("%s\n%v", check.What, err)
		}
	}
	report.Add(res)
}

// filtered reports whether -run selects a subset of the parity matrix.
func filtered() bool {
	f := flag.Lookup("test.run")
	return f != nil && strings.Contains(f.Value.String(), "/")
}

func implDriver(t *testing.T, root string) parity.Driver {
	switch impl := *flagImpl; {
	case impl == "go":
		return parity.FuncDriver{ImplName: "go", Fn: godriver.Run}
	case impl == "java":
		// Self-check: the reference against itself must be a clean sweep,
		// which validates the checks rather than an implementation.
		d, err := parity.StartJavaDriver(root)
		if err != nil {
			t.Fatal(err)
		}
		return selfCheck{d}
	default:
		name, command, err := externalImpl(impl)
		if err != nil {
			t.Fatalf(`-parity.impl must be "go", "java" or "name=command ...": %v`, err)
		}
		return parity.ExecDriver{ImplName: name, Command: command}
	}
}

// implName is what an implementation's name may look like: it names the
// report, known-gaps and recorded files.
var implName = regexp.MustCompile(`^[a-z0-9][a-z0-9_-]*$`)

// externalImpl parses an external driver's "name=command ..." spec.
func externalImpl(spec string) (name string, command []string, err error) {
	name, rest, ok := strings.Cut(spec, "=")
	command = strings.Fields(rest)
	switch {
	case !ok || len(command) == 0:
		return "", nil, fmt.Errorf("%q is not name=command", spec)
	case !implName.MatchString(name):
		return "", nil, fmt.Errorf("implementation name %q must be lower-case letters, digits, '-' and '_' (it names files)", name)
	}
	return name, command, nil
}

// selfCheck names a second reference JVM so its outputs stay separate.
type selfCheck struct{ *parity.JavaDriver }

func (selfCheck) Name() string { return "java-self" }
