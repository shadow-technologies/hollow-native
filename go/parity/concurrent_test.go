// SPDX-License-Identifier: Apache-2.0

package parity_test

import (
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"sync"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/parity"
	"github.com/shadow-technologies/hollow-native/go/producer"
)

type concurrentPerson struct {
	ID   int64 `hollow:"id,key"`
	Name string
}

type concurrentMovie struct {
	ID    int64 `hollow:"id,key"`
	Title string
	Tags  []string `hollow:"tags,set"`
	Cast  []concurrentPerson
	Votes map[string]int64
}

func concurrentMovieFor(id, cycle int) concurrentMovie {
	m := concurrentMovie{
		ID:    int64(id),
		Title: fmt.Sprintf("movie %d", id),
		Tags:  []string{fmt.Sprintf("tag-%d", id%7), fmt.Sprintf("only-%d", id)},
		Cast:  []concurrentPerson{{ID: int64(id % 50), Name: fmt.Sprintf("person %d", id%50)}, {ID: int64(1000 + id), Name: "extra"}},
		Votes: map[string]int64{"up": int64(id), "down": int64(id % 3)},
	}
	if id%9 == cycle {
		m.Title += fmt.Sprintf(" (cycle %d)", cycle)
	}
	return m
}

// TestConcurrentPopulationThroughJava produces the same delta chain twice
// with Go's producer, once populating every cycle from one goroutine and
// once from eight goroutines adding overlapping records, and has Java
// Hollow consume both: Java must follow the concurrent chain forward and
// backward to each version's snapshot (ordinals and checksum included), and
// see at every version the same data as in the sequential chain.
func TestConcurrentPopulationThroughJava(t *testing.T) {
	root, err := parity.RepoRoot()
	if err != nil {
		t.Fatal(err)
	}
	java, err := parity.StartJavaDriver(root)
	if err != nil {
		if errors.Is(err, parity.ErrNoJava) && os.Getenv("HOLLOW_PARITY_REQUIRE_JAVA") == "" {
			t.Skipf("skipping: %v", err)
		}
		t.Fatal(err)
	}
	defer java.Close()

	type chain struct {
		dir      string
		versions []int64
	}
	cycles := [][2]int{{0, 1500}, {400, 1800}, {0, 200}, {100, 2400}}
	produce := func(name string, goroutines int) chain {
		dir := filepath.Join(t.TempDir(), name)
		pub, err := producer.NewFilesystemPublisher(dir)
		if err != nil {
			t.Fatal(err)
		}
		next := int64(0)
		p, err := producer.New(pub, producer.WithVersionMinter(producer.VersionMinterFunc(func() int64 { next++; return next })),
			producer.WithBlobStagingDir(t.TempDir()))
		if err != nil {
			t.Fatal(err)
		}
		if err := p.InitializeDataModelFromStructs(concurrentMovie{}); err != nil {
			t.Fatal(err)
		}
		c := chain{dir: dir}
		for cycle, r := range cycles {
			v, err := p.RunCycle(context.Background(), func(s *producer.WriteState) error {
				var wg sync.WaitGroup
				errs := make(chan error, goroutines)
				for g := range goroutines {
					wg.Add(1)
					go func() {
						defer wg.Done()
						for id := r[0]; id < r[1]; id++ {
							// Each goroutine adds its share and its
							// neighbour's: every record is added twice,
							// concurrently.
							if share := id % goroutines; share == g || share == (g+1)%goroutines {
								if _, err := s.Add(concurrentMovieFor(id, cycle)); err != nil {
									errs <- err
									return
								}
							}
						}
					}()
				}
				wg.Wait()
				close(errs)
				return <-errs
			})
			if err != nil {
				t.Fatal(err)
			}
			c.versions = append(c.versions, v)
		}
		return c
	}
	seq, conc := produce("sequential", 1), produce("concurrent", 8)
	if fmt.Sprint(seq.versions) != fmt.Sprint(conc.versions) {
		t.Fatalf("chains over versions %v and %v", seq.versions, conc.versions)
	}
	versions := conc.versions

	var forward, backward []string
	forward = append(forward, fmt.Sprintf("snapshot:%d", versions[0]))
	backward = append(backward, fmt.Sprintf("snapshot:%d", versions[len(versions)-1]))
	for i := 1; i < len(versions); i++ {
		forward = append(forward, fmt.Sprintf("delta:%d-%d", versions[i-1], versions[i]))
		j := len(versions) - 1 - i
		backward = append(backward, fmt.Sprintf("reversedelta:%d-%d", versions[j+1], versions[j]))
	}
	concForward := dumpSteps(t, java, conc.dir, "java-concurrent-forward", forward)
	concBackward := dumpSteps(t, java, conc.dir, "java-concurrent-backward", backward)
	seqForward := dumpSteps(t, java, seq.dir, "java-sequential-forward", forward)
	reordered := 0
	for i, v := range versions {
		if concForward[i].ordinal != seqForward[i].ordinal {
			reordered++ // concurrency assigned ordinals in another order
		}
		snap := dumpSteps(t, java, conc.dir, fmt.Sprintf("java-concurrent-snapshot-%d", v), []string{fmt.Sprintf("snapshot:%d", v)})[0]
		for _, c := range []struct {
			what string
			got  stepDump
		}{{"forward deltas", concForward[i]}, {"reverse deltas", concBackward[len(versions)-1-i]}} {
			if c.got.ordinal != snap.ordinal || c.got.checksum != snap.checksum {
				t.Fatalf("version %d: Java's state through the %s differs from the snapshot\n%s", v, c.what, firstDiff(c.got.ordinal, snap.ordinal))
			}
		}
		if concForward[i].logical != seqForward[i].logical {
			t.Fatalf("version %d: the concurrently populated chain holds different data than the sequential one\n%s", v, firstDiff(concForward[i].logical, seqForward[i].logical))
		}
	}
	if reordered == 0 {
		// Otherwise the two chains are the same blobs, and the comparison
		// proves nothing about concurrent population.
		t.Fatal("the concurrent chain assigned every ordinal as the sequential one did")
	}
	t.Logf("Java followed a concurrently populated chain of %d versions forward and backward; data equal to the sequential chain (ordinals differ in %d versions)", len(versions), reordered)
}
