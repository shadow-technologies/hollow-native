// SPDX-License-Identifier: Apache-2.0

package producer

import (
	"context"
	"errors"
	"fmt"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// holes reports, per type, how many unpopulated ordinals lie below the
// highest populated one.
func holes(e *read.Engine) map[string]int {
	out := map[string]int{}
	for _, t := range e.Types {
		maxOrdinal, n := int32(-1), 0
		for o := range ordinals(t) {
			maxOrdinal = max(maxOrdinal, o)
			n++
		}
		out[t.Schema.Name] = int(maxOrdinal) + 1 - n
	}
	return out
}

func TestRunCompactionCycleFillsHoles(t *testing.T) {
	pub := NewInMemoryPublisher()
	rec := &recorder{}
	p := newTestProducer(t, pub, WithListener(rec))
	if v, err := p.RunCompactionCycle(context.Background(), write.CompactionConfig{}); err != nil || v != VersionNone {
		t.Fatalf("compaction without a previous state = %d, %v; want VersionNone", v, err)
	}
	mustCycle(t, p, movies("a", "b", "c", "d", "e", "f"))
	// Keep only the last two movies: ordinals 0..3 of both types become holes.
	mustCycle(t, p, func(s *WriteState) error {
		e := s.Engine()
		for i := 4; i < 6; i++ {
			ref, err := e.AddString(string(rune('a' + i)))
			if err != nil {
				return err
			}
			if _, err := e.Add("Movie", write.Record{"id": int64(i + 1), "title": write.Ref(ref)}); err != nil {
				return err
			}
		}
		return nil
	})
	before := snapshotOf(t, pub, 2)
	if h := holes(before); h["Movie"] != 4 || h["String"] != 4 {
		t.Fatalf("holes before compaction = %v", h)
	}
	v, err := p.RunCompactionCycle(context.Background(), write.CompactionConfig{})
	if err != nil || v != 3 {
		t.Fatalf("RunCompactionCycle() = %d, %v; want 3", v, err)
	}
	if !contains(rec.events, "cycleComplete 3 ok=true") {
		t.Fatalf("events %v", rec.events)
	}
	after := snapshotOf(t, pub, 3)
	// String is compacted; Movie, which references it, is rewritten into
	// its lowest free ordinals.
	if h := holes(after); h["Movie"] != 0 || h["String"] != 0 {
		t.Fatalf("holes after compaction = %v", h)
	}
	if logical(after) != logical(before) {
		t.Fatalf("compaction changed the data:\n%s\nwas\n%s", logical(after), logical(before))
	}
	requireChain(t, pub, 1, 2, 3)
	if v, err := p.RunCompactionCycle(context.Background(), write.CompactionConfig{}); err != nil || v != VersionNone {
		t.Fatalf("second RunCompactionCycle() = %d, %v; want VersionNone", v, err)
	}
	// Normal cycles continue the chain.
	mustCycle(t, p, movies("a", "b"))
	requireChain(t, pub, 1, 2, 3, 4)
}

func TestCompactionThresholds(t *testing.T) {
	pub := NewInMemoryPublisher()
	p := newTestProducer(t, pub)
	moviesFrom := func(first int) func(*WriteState) error {
		return func(s *WriteState) error {
			e := s.Engine()
			for id := first; id <= 40; id++ {
				ref, err := e.AddString(fmt.Sprintf("title %d", id))
				if err != nil {
					return err
				}
				if _, err := e.Add("Movie", write.Record{"id": int64(id), "title": write.Ref(ref)}); err != nil {
					return err
				}
			}
			return nil
		}
	}
	mustCycle(t, p, moviesFrom(1))
	mustCycle(t, p, moviesFrom(11)) // 10 holes in 40 ordinals: 25%
	if v, err := p.RunCompactionCycle(context.Background(), write.CompactionConfig{MinCandidateHolePercentage: 25}); err != nil || v != VersionNone {
		t.Fatalf("compaction at the percentage threshold = %d, %v; want none (Java compares strictly)", v, err)
	}
	if v, err := p.RunCompactionCycle(context.Background(), write.CompactionConfig{MinCandidateHoleCostInBytes: 1 << 20}); err != nil || v != VersionNone {
		t.Fatalf("compaction below the cost threshold = %d, %v; want none", v, err)
	}
	v, err := p.RunCompactionCycle(context.Background(), write.CompactionConfig{MinCandidateHolePercentage: 24})
	if err != nil || v != 3 {
		t.Fatalf("compaction above the threshold = %d, %v; want 3", v, err)
	}
	if h := holes(snapshotOf(t, pub, 3)); h["Movie"] != 0 || h["String"] != 0 {
		t.Fatalf("holes after compaction = %v", h)
	}
	requireChain(t, pub, 1, 2, 3)
}

// TestGradualCompaction relocates a bounded number of records per cycle
// (maxDeltaBytesPerCycle) and converges over several cycles.
func TestGradualCompaction(t *testing.T) {
	pub := NewInMemoryPublisher()
	itemSchema := must(schema.Object("Item", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "payload", Type: schema.String},
	}, "id"))
	bagSchema := must(schema.List("ListOfItem", "Item"))
	p, err := New(pub, WithVersionMinter(counter()), WithBlobStager(NewInMemoryBlobStager()))
	if err != nil {
		t.Fatal(err)
	}
	if err := p.InitializeDataModel(itemSchema, bagSchema); err != nil {
		t.Fatal(err)
	}
	items := func(ids ...int) func(*WriteState) error {
		return func(s *WriteState) error {
			e := s.Engine()
			var refs []write.Ref
			for _, id := range ids {
				o, err := e.Add("Item", write.Record{"id": int64(id), "payload": fmt.Sprintf("payload of item %04d", id)})
				if err != nil {
					return err
				}
				refs = append(refs, write.Ref(o))
			}
			// One list references the last item, so compaction rewrites it.
			_, err := e.AddList("ListOfItem", refs[len(refs)-1:])
			return err
		}
	}
	var all []int
	for i := range 200 {
		all = append(all, i)
	}
	mustCycle(t, p, items(all...))
	mustCycle(t, p, items(all[150:]...)) // 150 holes, 50 records to move
	versions := []int64{1, 2}
	budget := write.CompactionConfig{ApproxDeltaBytesPerCycle: 400}
	for range 50 {
		v, err := p.RunCompactionCycle(context.Background(), budget)
		if err != nil {
			t.Fatal(err)
		}
		if v == VersionNone {
			break
		}
		versions = append(versions, v)
	}
	if n := len(versions) - 2; n < 2 {
		t.Fatalf("compaction took %d cycles; a 400-byte budget should need several", n)
	}
	final := snapshotOf(t, pub, versions[len(versions)-1])
	if h := holes(final); h["Item"] != 0 {
		t.Fatalf("holes after converging = %v", h)
	}
	if logical(final) != logical(snapshotOf(t, pub, 2)) {
		t.Fatalf("compaction changed the data")
	}
	requireChain(t, pub, versions...)

	// A budget below one record's churn compacts nothing.
	mustCycle(t, p, items(all[100:]...))
	if v, err := p.RunCompactionCycle(context.Background(), write.CompactionConfig{ApproxDeltaBytesPerCycle: 1}); err != nil || v != VersionNone {
		t.Fatalf("compaction with a 1-byte budget = %d, %v; want none", v, err)
	}
}

func TestCompactorRefusesAStaleReadState(t *testing.T) {
	pub := NewInMemoryPublisher()
	p := newTestProducer(t, pub)
	mustCycle(t, p, movies("a", "b", "c"))
	stale := snapshotOf(t, pub, 1)
	mustCycle(t, p, movies("c"))
	e := p.WriteEngine()
	e.PrepareForNextCycle()
	c, err := write.NewCompactor(e, stale, write.CompactionConfig{})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := c.Compact(); !errors.Is(err, write.ErrCompactorStale) {
		t.Fatalf("Compact() with a stale read state error = %v", err)
	}
}

func contains(events []string, e string) bool {
	for _, x := range events {
		if x == e {
			return true
		}
	}
	return false
}
