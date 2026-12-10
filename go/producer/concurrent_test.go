// SPDX-License-Identifier: Apache-2.0

package producer

import (
	"context"
	"errors"
	"fmt"
	"sync"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/write"
)

type concurrentActor struct {
	ID   int64 `hollow:"id"`
	Name string
}

type concurrentShow struct {
	ID     int64 `hollow:"id,key"`
	Title  string
	Actors []concurrentActor
	Tags   []string `hollow:"tags,set"`
	Scores map[string]int64
}

func concurrentShowFor(id, cycle int) concurrentShow {
	s := concurrentShow{
		ID:     int64(id),
		Title:  fmt.Sprint("show ", id),
		Actors: []concurrentActor{{ID: int64(id % 30), Name: fmt.Sprint("actor ", id%30)}, {ID: int64(id % 7), Name: fmt.Sprint("actor ", id%7)}},
		Tags:   []string{fmt.Sprint("tag ", id%5)},
		Scores: map[string]int64{"a": int64(id % 4)},
	}
	if id%10 == cycle%10 { // some records change every cycle
		s.Title += fmt.Sprint(" v", cycle)
	}
	return s
}

// TestConcurrentPopulate runs the same chain through two producers, one
// populating each cycle sequentially and one from eight goroutines adding
// overlapping records through WriteState.Add: every version holds the same
// data, and the concurrent chain keeps Hollow's integrity invariant forward
// and backward.
func TestConcurrentPopulate(t *testing.T) {
	seqPub, concPub := NewInMemoryPublisher(), NewInMemoryPublisher()
	seq, conc := newTestProducer(t, seqPub), newTestProducer(t, concPub)
	cycles := [][2]int{{0, 1200}, {300, 1500}, {0, 100}, {50, 2000}, {50, 2000}}
	var versions []int64
	for c, r := range cycles {
		ids := r
		sv := mustCycle(t, seq, func(s *WriteState) error {
			for id := ids[0]; id < ids[1]; id++ {
				if _, err := s.Add(concurrentShowFor(id, c)); err != nil {
					return err
				}
			}
			return nil
		})
		cv := mustCycle(t, conc, func(s *WriteState) error {
			const goroutines = 8
			var wg sync.WaitGroup
			errs := make(chan error, goroutines)
			for g := range goroutines {
				wg.Add(1)
				go func() {
					defer wg.Done()
					// Each goroutine adds a share of the shows, and every
					// show of a neighbouring share again.
					for id := ids[0]; id < ids[1]; id++ {
						if share := id % goroutines; share == g || share == (g+1)%goroutines {
							if _, err := s.Add(concurrentShowFor(id, c)); err != nil {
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
		if sv != cv {
			t.Fatalf("cycle %d: versions %d and %d", c, sv, cv)
		}
		if len(versions) == 0 || versions[len(versions)-1] != cv {
			versions = append(versions, cv)
		}
		if got, want := logical(snapshotOf(t, concPub, cv)), logical(snapshotOf(t, seqPub, sv)); got != want {
			t.Fatalf("cycle %d: the concurrently populated state differs from the sequential one", c)
		}
	}
	requireChain(t, concPub, versions...)
}

// TestConcurrentPopulateThroughFailureCompactionAndRestore runs a chain
// through a cycle that fails validation (the write engine returns to the
// previous state), a compaction cycle and a restore, populating every
// cycle from eight goroutines, beside a producer populating sequentially:
// every published state holds the same data, and each segment of the
// concurrent chain keeps the integrity invariant.
func TestConcurrentPopulateThroughFailureCompactionAndRestore(t *testing.T) {
	type run struct {
		pub  *InMemoryPublisher
		p    *Producer
		fail bool
	}
	newRun := func() *run {
		r := &run{pub: NewInMemoryPublisher()}
		r.p = newTestProducer(t, r.pub, WithValidator(NamedValidator("toggle", func(context.Context, *ReadState) error {
			if r.fail {
				return errors.New("forced failure")
			}
			return nil
		})))
		return r
	}
	populate := func(goroutines, cycle int, ids [2]int) func(*WriteState) error {
		return func(s *WriteState) error {
			var wg sync.WaitGroup
			errs := make(chan error, goroutines)
			for g := range goroutines {
				wg.Add(1)
				go func() {
					defer wg.Done()
					for id := ids[0]; id < ids[1]; id++ {
						if share := id % goroutines; share == g || share == (g+1)%goroutines {
							if _, err := s.Add(concurrentShowFor(id, cycle)); err != nil {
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
		}
	}
	seq, conc := newRun(), newRun()
	type step struct {
		kind  string // cycle, fail, compact, restore
		cycle int
		ids   [2]int
	}
	steps := []step{
		{"cycle", 0, [2]int{0, 3000}},
		{"fail", 1, [2]int{0, 5000}},
		{"cycle", 2, [2]int{2500, 3000}}, // removes most records: holes
		{"compact", 0, [2]int{}},
		{"cycle", 3, [2]int{2000, 3500}},
		{"restore", 0, [2]int{}}, // back to the compacted version
		{"cycle", 4, [2]int{0, 1000}},
	}
	var segment []int64 // the versions of the current delta chain segment
	var compacted int64
	for i, st := range steps {
		var sv, cv int64
		switch st.kind {
		case "cycle", "fail":
			seq.fail, conc.fail = st.kind == "fail", st.kind == "fail"
			var serr, cerr error
			sv, serr = seq.p.RunCycle(context.Background(), populate(1, st.cycle, st.ids))
			cv, cerr = conc.p.RunCycle(context.Background(), populate(8, st.cycle, st.ids))
			if (serr != nil) != (st.kind == "fail") || (cerr != nil) != (st.kind == "fail") {
				t.Fatalf("step %d: errors %v and %v", i, serr, cerr)
			}
			if st.kind == "fail" {
				continue
			}
		case "compact":
			var err error
			if sv, err = seq.p.RunCompactionCycle(context.Background(), write.CompactionConfig{}); err != nil {
				t.Fatal(err)
			}
			if cv, err = conc.p.RunCompactionCycle(context.Background(), write.CompactionConfig{}); err != nil {
				t.Fatal(err)
			}
			if cv == VersionNone {
				t.Fatalf("step %d: nothing to compact", i)
			}
			compacted = cv
		case "restore":
			for _, r := range []*run{seq, conc} {
				if err := r.p.RestoreState(compacted, snapshotOf(t, r.pub, compacted)); err != nil {
					t.Fatal(err)
				}
			}
			requireChain(t, conc.pub, segment...)
			segment = []int64{compacted}
			continue
		}
		if sv != cv {
			t.Fatalf("step %d: versions %d and %d", i, sv, cv)
		}
		if got, want := logical(snapshotOf(t, conc.pub, cv)), logical(snapshotOf(t, seq.pub, sv)); got != want {
			t.Fatalf("step %d: the concurrently populated state differs from the sequential one", i)
		}
		segment = append(segment, cv)
	}
	requireChain(t, conc.pub, segment...)
}
