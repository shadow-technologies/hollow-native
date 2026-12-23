// SPDX-License-Identifier: Apache-2.0

package producer

import (
	"context"
	"errors"
	"fmt"
	"io"
	"math/bits"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/blob"
	"github.com/shadow-technologies/hollow-native/go/checksum"
	"github.com/shadow-technologies/hollow-native/go/write"
)

func TestFirstCyclePublishesSnapshotAndHeader(t *testing.T) {
	pub := NewInMemoryPublisher()
	p := newTestProducer(t, pub)
	if v := mustCycle(t, p, movies("a", "b")); v != 1 {
		t.Fatalf("RunCycle() = %d, want 1", v)
	}
	if got, want := pub.Names(), []string{"header-1", "snapshot-1"}; !slices.Equal(got, want) {
		t.Fatalf("published %v, want %v", got, want)
	}
	state := snapshotOf(t, pub, 1)
	if got := logical(state); got != `Movie: (1,("a")) (2,("b"))`+"\nString: (\"a\") (\"b\")" {
		t.Fatalf("snapshot holds\n%s", got)
	}
	if p.ReadState() == nil || p.ReadState().Version != 1 || p.LastVersion() != 1 {
		t.Fatalf("producer state = %+v, last version %d", p.ReadState(), p.LastVersion())
	}
}

func TestDeltaChainSatisfiesIntegrityInvariant(t *testing.T) {
	pub := NewInMemoryPublisher()
	p := newTestProducer(t, pub)
	mustCycle(t, p, movies("a", "b", "c"))
	mustCycle(t, p, movies("a", "x", "c", "d"))
	mustCycle(t, p, movies("d"))
	mustCycle(t, p, movies("e", "f", "g", "h", "i"))
	requireChain(t, pub, 1, 2, 3, 4)
}

func TestReadStateStaysAtItsVersion(t *testing.T) {
	for _, integrity := range []bool{true, false} {
		t.Run(fmt.Sprintf("integrity=%v", integrity), func(t *testing.T) {
			pub := NewInMemoryPublisher()
			p := newTestProducer(t, pub, WithIntegrityCheck(integrity))
			mustCycle(t, p, movies("a"))
			first := p.ReadState()
			mustCycle(t, p, movies("b", "c"))
			if got := first.Engine.Header.HeaderTags[HeaderTagToVersion]; got != "1" || first.PopulatedOrdinals("Movie").Len() != 1 {
				t.Fatalf("held version %d now has version tag %q and records %s", first.Version, got, logical(first.Engine))
			}
		})
	}
}

func TestFailedCycleDoesNotAdvanceSnapshotSchedule(t *testing.T) {
	for _, reject := range []int64{2, 3} {
		t.Run(fmt.Sprintf("reject=%d", reject), func(t *testing.T) {
			pub := NewInMemoryPublisher()
			p := newTestProducer(t, PublisherFunc(pub.Publish), WithNumStatesBetweenSnapshots(1),
				WithValidator(NamedValidator("reject", func(_ context.Context, s *ReadState) error {
					if s.Version == reject {
						return errors.New("rejected")
					}
					return nil
				})))
			for v := int64(1); v <= 4; v++ {
				_, err := p.RunCycle(context.Background(), movies(fmt.Sprint(v)))
				if (err != nil) != (v == reject) {
					t.Fatalf("cycle %d: %v", v, err)
				}
			}
			// The third successful state always gets a snapshot. A rejected
			// snapshot may remain in this store, as it does with Java.
			if _, ok := pub.Snapshot(4); !ok {
				t.Fatalf("snapshot 4 missing from %v", pub.Names())
			}
			if _, ok := pub.Snapshot(3); ok != (reject == 3) {
				t.Fatalf("unexpected snapshot schedule: %v", pub.Names())
			}
		})
	}
}

func TestUnchangedCyclePublishesNothing(t *testing.T) {
	pub := NewInMemoryPublisher()
	rec := &recorder{}
	p := newTestProducer(t, pub, WithListener(rec))
	mustCycle(t, p, movies("a", "b"))
	// The same records in another order are the same state.
	v, err := p.RunCycle(context.Background(), func(s *WriteState) error {
		e := s.Engine()
		for _, m := range []struct {
			id    int64
			title string
		}{{2, "b"}, {1, "a"}} {
			ref, err := e.AddString(m.title)
			if err != nil {
				return err
			}
			if _, err := e.Add("Movie", write.Record{"id": m.id, "title": write.Ref(ref)}); err != nil {
				return err
			}
		}
		return nil
	})
	if err != nil || v != 1 {
		t.Fatalf("RunCycle() = %d, %v; want the unchanged version 1", v, err)
	}
	if !slices.Contains(rec.events, "noDelta 2") || slices.Contains(rec.events, "publishStart 2") {
		t.Fatalf("events %v: want a no-delta cycle 2 without publishing", rec.events)
	}
	if got := pub.Names(); len(got) != 2 {
		t.Fatalf("published %v", got)
	}
	// The chain continues from version 1.
	mustCycle(t, p, movies("a", "c"))
	if _, ok := pub.Delta(1, 3); !ok {
		t.Fatalf("delta 1-3 missing: %v", pub.Names())
	}
}

func TestEmptyFirstCyclePublishesNothing(t *testing.T) {
	pub := NewInMemoryPublisher()
	rec := &recorder{}
	p := newTestProducer(t, pub, WithListener(rec))
	v, err := p.RunCycle(context.Background(), func(*WriteState) error { return nil })
	if err != nil || v != VersionNone {
		t.Fatalf("RunCycle() = %d, %v; want VersionNone", v, err)
	}
	if len(pub.Names()) != 0 {
		t.Fatalf("empty first cycle published %v", pub.Names())
	}
	if want := []string{"newDeltaChain 1", "cycleStart 1", "populateStart 1", "populateComplete 1 ok=true", "noDelta 1", "cycleComplete 1 ok=true"}; !slices.Equal(rec.events, want) {
		t.Fatalf("events\n%v\nwant\n%v", rec.events, want)
	}
}

func TestFailedPopulateKeepsPreviousState(t *testing.T) {
	pub := NewInMemoryPublisher()
	p := newTestProducer(t, pub)
	mustCycle(t, p, movies("a"))
	boom := errors.New("boom")
	_, err := p.RunCycle(context.Background(), func(s *WriteState) error {
		if err := movies("x", "y")(s); err != nil {
			return err
		}
		return boom
	})
	if !errors.Is(err, boom) {
		t.Fatalf("cycle 2 error = %v, want boom", err)
	}
	mustCycle(t, p, movies("a", "b"))
	requireChain(t, pub, 1, 3)
	if got := logical(snapshotOf(t, pub, 3)); strings.Contains(got, `"x"`) {
		t.Fatalf("records of the failed cycle leaked into version 3:\n%s", got)
	}
}

func TestFailedValidationRollsBack(t *testing.T) {
	pub := NewInMemoryPublisher()
	ann := &InMemoryAnnouncer{}
	var calls []string
	fail := true
	p := newTestProducer(t, pub, WithAnnouncer(ann),
		WithValidator(
			NamedValidator("first", func(_ context.Context, s *ReadState) error {
				calls = append(calls, "first "+strconv.FormatInt(s.Version, 10))
				if s.Version == 2 && fail {
					return errors.New("too few movies")
				}
				return nil
			}),
			NamedValidator("second", func(_ context.Context, s *ReadState) error {
				calls = append(calls, "second "+strconv.FormatInt(s.Version, 10))
				return nil
			}),
		))
	mustCycle(t, p, movies("a", "b"))
	before := checksum.ForEngine(*p.ReadState().Engine)

	_, err := p.RunCycle(context.Background(), movies("z"))
	var verr *ValidationStatusError
	if !errors.As(err, &verr) {
		t.Fatalf("cycle 2 error = %v, want a ValidationStatusError", err)
	}
	if len(verr.Status.Results) != 2 || verr.Status.Results[0].Name != "first" || verr.Status.Results[0].Passed() || !verr.Status.Results[1].Passed() {
		t.Fatalf("validation status = %+v", verr.Status)
	}
	// Every validator runs, in order, even after one fails.
	if want := []string{"first 1", "second 1", "first 2", "second 2"}; !slices.Equal(calls, want) {
		t.Fatalf("validator calls %v, want %v", calls, want)
	}
	if ann.Latest() != 1 || p.LastVersion() != 1 || p.ReadState().Version != 1 {
		t.Fatalf("after the failed cycle: announced %d, last %d, read state %d; want 1", ann.Latest(), p.LastVersion(), p.ReadState().Version)
	}
	if got := checksum.ForEngine(*p.ReadState().Engine); got != before {
		t.Fatalf("read state was not rolled back: checksum %d, want %d", got, before)
	}

	// The write state was rolled back too: the next cycle's delta starts
	// at the announced version and holds none of version 2's records.
	mustCycle(t, p, movies("a", "b", "c"))
	requireChain(t, pub, 1, 3)
	if ann.Latest() != 3 {
		t.Fatalf("announced %d, want 3", ann.Latest())
	}
}

func TestSkipValidation(t *testing.T) {
	pub := NewInMemoryPublisher()
	rec := &recorder{}
	skip := true
	ran := 0
	p := newTestProducer(t, pub, WithListener(rec), WithSkipValidation(func() bool { return skip }),
		WithValidator(NamedValidator("v", func(context.Context, *ReadState) error { ran++; return errors.New("never valid") })))
	mustCycle(t, p, movies("a"))
	if ran != 0 || slices.ContainsFunc(rec.events, func(e string) bool { return strings.HasPrefix(e, "validation") }) {
		t.Fatalf("skipped validation ran %d validators; events %v", ran, rec.events)
	}
	skip = false
	if _, err := p.RunCycle(context.Background(), movies("b")); err == nil || ran != 1 {
		t.Fatalf("validation not run once skipping stopped: err %v, ran %d", err, ran)
	}
}

func TestFailedAnnouncementRollsBack(t *testing.T) {
	pub := NewInMemoryPublisher()
	fail := false
	p := newTestProducer(t, pub, WithAnnouncer(AnnouncerFunc(func(context.Context, int64) error {
		if fail {
			return errors.New("announcement store down")
		}
		return nil
	})))
	mustCycle(t, p, movies("a"))
	fail = true
	if _, err := p.RunCycle(context.Background(), movies("b")); err == nil {
		t.Fatalf("cycle with a failing announcer succeeded")
	}
	fail = false
	mustCycle(t, p, movies("c"))
	requireChain(t, pub, 1, 3)
}

func TestListenerEventsOfAPublishingCycle(t *testing.T) {
	pub := NewInMemoryPublisher()
	rec := &recorder{}
	p := newTestProducer(t, pub, WithListener(rec), WithAnnouncer(&InMemoryAnnouncer{}),
		WithValidator(NamedValidator("v", func(context.Context, *ReadState) error { return nil })))
	mustCycle(t, p, movies("a"))
	rec.events = nil
	mustCycle(t, p, movies("b"))
	want := []string{
		"cycleStart 2",
		"populateStart 2", "populateComplete 2 ok=true",
		"publishStart 2",
		"stage snapshot-2 ok=true",
		"stage delta-1-2 ok=true", "stage reversedelta-2-1 ok=true",
		"publish delta-1-2 ok=true", "publish reversedelta-2-1 ok=true",
		"publish snapshot-2 ok=true",
		"publishComplete 2 ok=true",
		"integrityStart 2", "integrityComplete 2 ok=true",
		"validationStart 2", "validationComplete 2 passed=true",
		"announceStart 2", "announceComplete 2 ok=true",
		"cycleComplete 2 ok=true",
	}
	if !slices.Equal(rec.events, want) {
		t.Fatalf("events\n%s\nwant\n%s", strings.Join(rec.events, "\n"), strings.Join(want, "\n"))
	}
	p.RemoveListener(rec)
	rec.events = nil
	mustCycle(t, p, movies("c"))
	if len(rec.events) != 0 {
		t.Fatalf("removed listener got %v", rec.events)
	}
	if err := p.AddListener(struct{}{}); err == nil {
		t.Fatalf("AddListener accepted a value implementing no listener interface")
	}
}

func TestHeaderTags(t *testing.T) {
	pub := NewInMemoryPublisher()
	p := newTestProducer(t, pub)
	p.WriteEngine().SetHeaderTag("app.tag", "v1")
	mustCycle(t, p, movies("a"))
	mustCycle(t, p, movies("b"))
	s1, s2 := snapshotOf(t, pub, 1), snapshotOf(t, pub, 2)
	for _, c := range []struct {
		version     int64
		tags        map[string]string
		wantVersion string
		wantCounter string
	}{{1, s1.Header.HeaderTags, "1", "1"}, {2, s2.Header.HeaderTags, "2", "2"}} {
		if c.tags["app.tag"] != "v1" || c.tags[HeaderTagToVersion] != c.wantVersion || c.tags[HeaderTagDeltaChainCounter] != c.wantCounter ||
			c.tags[HeaderTagSchemaHash] == "" || c.tags[HeaderTagCycleStart] == "" || c.tags[HeaderTagPartitionedOrdinalMap] != "false" {
			t.Fatalf("version %d tags = %v", c.version, c.tags)
		}
		if _, ok := c.tags[HeaderTagSchemaChange]; ok {
			t.Fatalf("version %d marks a schema change: %v", c.version, c.tags)
		}
	}
	// A new type changes the schema.
	extra := must(schemaObject("Extra"))
	if err := p.InitializeDataModel(extra); err != nil {
		t.Fatal(err)
	}
	mustCycle(t, p, movies("c"))
	if got := snapshotOf(t, pub, 3).Header.HeaderTags[HeaderTagSchemaChange]; got != "true" {
		t.Fatalf("schema change tag = %q, want true", got)
	}
	requireChain(t, pub, 1, 2, 3)
	// The reverse delta carries the previous state's tags.
	data, _ := pub.ReverseDelta(3, 2)
	state := snapshotOf(t, pub, 3)
	applyDelta(t, state, data, true, "reverse delta 3-2")
	if got := state.Header.HeaderTags[HeaderTagToVersion]; got != "2" {
		t.Fatalf("reverse delta to.version tag = %q, want 2", got)
	}
}

func TestNumStatesBetweenSnapshots(t *testing.T) {
	pub := NewInMemoryPublisher()
	p := newTestProducer(t, pub, WithNumStatesBetweenSnapshots(2), WithIntegrityCheck(false))
	for i := range 7 {
		mustCycle(t, p, movies(strings.Repeat("x", i+1)))
	}
	if got, want := pub.SnapshotVersions(), []int64{1, 4, 7}; !slices.Equal(got, want) {
		t.Fatalf("snapshots at %v, want %v", got, want)
	}
	requireChain(t, pub, 1, 2, 3, 4, 5, 6, 7)
}

func TestVersionMinterAndDefault(t *testing.T) {
	pub := NewInMemoryPublisher()
	p, err := New(pub, WithBlobStager(NewInMemoryBlobStager()))
	if err != nil {
		t.Fatal(err)
	}
	if err := p.InitializeDataModel(movieSchema, stringSchema); err != nil {
		t.Fatal(err)
	}
	v, err := p.RunCycle(context.Background(), movies("a"))
	if err != nil {
		t.Fatal(err)
	}
	// yyyyMMddHHmmss + 3-digit counter.
	if s := strconv.FormatInt(v, 10); len(s) != 17 || !strings.HasPrefix(s, "20") {
		t.Fatalf("default minter version %d", v)
	}
	if a, b := (VersionMinterWithCounter{}).Mint(), (VersionMinterWithCounter{}).Mint(); a == b {
		t.Fatalf("minter repeated %d", a)
	}
}

func TestRestoreContinuesTheChain(t *testing.T) {
	pub := NewInMemoryPublisher()
	p := newTestProducer(t, pub)
	mustCycle(t, p, movies("a", "b", "c"))
	mustCycle(t, p, movies("a", "c"))

	rec := &recorder{}
	restored := newTestProducer(t, pub, WithListener(rec), WithVersionMinter(VersionMinterFunc(func() int64 { return 3 })))
	if err := restored.RestoreState(2, snapshotOf(t, pub, 2)); err != nil {
		t.Fatalf("Restore() error = %v", err)
	}
	if restored.LastVersion() != 2 {
		t.Fatalf("LastVersion() = %d after restore", restored.LastVersion())
	}
	// The same state publishes nothing.
	if v := mustCycle(t, restored, movies("a", "c")); v != 2 {
		t.Fatalf("unchanged cycle after restore = %d", v)
	}
	mustCycle(t, restored, movies("a", "c", "d"))
	requireChain(t, pub, 1, 2, 3)
	if !slices.Contains(rec.events, "restoreComplete 2 ok=true") {
		t.Fatalf("events %v", rec.events)
	}
}

func TestRestoreKeepsReferencedTypesOnly(t *testing.T) {
	pub := NewInMemoryPublisher()
	p := newTestProducer(t, pub)
	other := must(schemaObject("Other"))
	if err := p.InitializeDataModel(other); err != nil {
		t.Fatal(err)
	}
	mustCycle(t, p, func(s *WriteState) error {
		if _, err := s.Engine().Add("Other", write.Record{"id": int64(1)}); err != nil {
			return err
		}
		return movies("a")(s)
	})
	// A producer whose data model is only Movie keeps String, which Movie
	// references, and drops Other.
	restored, err := New(pub, WithVersionMinter(VersionMinterFunc(func() int64 { return 2 })), WithBlobStager(NewInMemoryBlobStager()))
	if err != nil {
		t.Fatal(err)
	}
	if err := restored.InitializeDataModel(movieSchema); err != nil {
		t.Fatal(err)
	}
	if err := restored.RestoreState(1, snapshotOf(t, pub, 1)); err != nil {
		t.Fatal(err)
	}
	var names []string
	for _, s := range restored.WriteEngine().Schemas() {
		names = append(names, s.Name)
	}
	slices.Sort(names)
	if !slices.Equal(names, []string{"Movie", "String"}) {
		t.Fatalf("restored types %v", names)
	}
	mustCycle(t, restored, movies("a", "b"))
	if got := logical(snapshotOf(t, pub, 2)); strings.Contains(got, "Other") {
		t.Fatalf("dropped type published:\n%s", got)
	}
}

// corruptingStager stages blobs in memory, flipping a byte of every delta.
type corruptingStager struct{ on bool }

func (s *corruptingStager) Stage(bt BlobType, from, to int64, write func(io.Writer) error) (StagedBlob, error) {
	b, err := NewInMemoryBlobStager().Stage(bt, from, to, write)
	if err == nil && s.on && bt == DeltaBlob {
		mb := b.(*memoryBlob)
		mb.data[len(mb.data)-1] ^= 0x55
	}
	return b, err
}

func TestIntegrityCheckFailureRollsBack(t *testing.T) {
	pub := NewInMemoryPublisher()
	stager := &corruptingStager{}
	p := newTestProducer(t, pub, WithBlobStager(stager))
	mustCycle(t, p, movies("a", "b"))
	before := checksum.ForEngine(*p.ReadState().Engine)
	stager.on = true
	_, err := p.RunCycle(context.Background(), movies("a", "b", "c", "d"))
	if !IsIntegrityCheckFailure(err) {
		t.Fatalf("cycle with a corrupt delta: error %v, want an integrity check failure", err)
	}
	stager.on = false
	if rs := p.ReadState(); rs == nil || rs.Version != 1 || checksum.ForEngine(*rs.Engine) != before {
		t.Fatalf("read state not back at version 1: %+v", rs)
	}
	mustCycle(t, p, movies("a", "b", "c", "d"))
	requireChain(t, pub, 1, 3)
}

func TestMetrics(t *testing.T) {
	pub := NewInMemoryPublisher()
	var collected []Metrics
	p := newTestProducer(t, pub, WithMetricsCollector(collectorFunc(func(m Metrics) { collected = append(collected, m) })))
	mustCycle(t, p, movies("a", "b"))
	_, _ = p.RunCycle(context.Background(), func(*WriteState) error { return errors.New("x") })
	m := p.Metrics()
	if m.CyclesCompleted != 2 || m.CyclesSucceeded != 1 || m.CyclesFailed != 1 || m.LastAnnouncedVersion != 1 || m.TotalPopulatedOrdinals != 4 {
		t.Fatalf("metrics = %+v", m)
	}
	if len(collected) != 2 {
		t.Fatalf("collector called %d times", len(collected))
	}
	mustCycle(t, p, movies("a", "b")) // no change
	if m := p.Metrics(); m.TotalPopulatedOrdinals != 4 || m.CyclesSucceeded != 2 {
		t.Fatalf("metrics after a no-change cycle = %+v", m)
	}
}

type collectorFunc func(Metrics)

func (f collectorFunc) Collect(m Metrics) { f(m) }

func TestFilesystemPublisherAndAnnouncer(t *testing.T) {
	dir := t.TempDir()
	pub, err := NewFilesystemPublisher(dir)
	if err != nil {
		t.Fatal(err)
	}
	ann, err := NewFilesystemAnnouncer(dir)
	if err != nil {
		t.Fatal(err)
	}
	staging := t.TempDir()
	p, err := New(pub, WithAnnouncer(ann), WithVersionMinter(counter()), WithBlobStagingDir(staging))
	if err != nil {
		t.Fatal(err)
	}
	if err := p.InitializeDataModel(movieSchema, stringSchema); err != nil {
		t.Fatal(err)
	}
	mustCycle(t, p, movies("a"))
	mustCycle(t, p, movies("b"))
	entries, err := os.ReadDir(dir)
	if err != nil {
		t.Fatal(err)
	}
	var names []string
	for _, e := range entries {
		names = append(names, e.Name())
	}
	want := []string{"announced.version", "delta-1-2", "header-1", "header-2", "reversedelta-2-1", "snapshot-1", "snapshot-2"}
	if !slices.Equal(names, want) {
		t.Fatalf("blob store holds %v, want %v", names, want)
	}
	if data, _ := os.ReadFile(filepath.Join(dir, blob.AnnouncementFile)); string(data) != "2" {
		t.Fatalf("announced.version = %q, want \"2\"", data)
	}
	if v, ok, err := blob.ReadAnnouncement(dir); err != nil || !ok || v != 2 {
		t.Fatalf("blob.ReadAnnouncement() = %d, %v, %v", v, ok, err)
	}
	if left, _ := os.ReadDir(staging); len(left) != 0 {
		t.Fatalf("staged blobs left behind: %d", len(left))
	}
}

func TestRunCycleRejectsNilPopulate(t *testing.T) {
	p := newTestProducer(t, NewInMemoryPublisher())
	if _, err := p.RunCycle(context.Background(), nil); err == nil {
		t.Fatalf("RunCycle(nil) succeeded")
	}
	if _, err := New(nil); err == nil {
		t.Fatalf("New(nil) succeeded")
	}
}

func TestSchemaChangeAddingAPopulatedType(t *testing.T) {
	pub := NewInMemoryPublisher()
	p := newTestProducer(t, pub)
	mustCycle(t, p, movies("a", "b"))
	if err := p.InitializeDataModel(must(schemaObject("Extra"))); err != nil {
		t.Fatal(err)
	}
	v, err := p.RunCycle(context.Background(), func(s *WriteState) error {
		if _, err := s.Engine().Add("Extra", write.Record{"id": int64(7)}); err != nil {
			return err
		}
		return movies("a", "c")(s)
	})
	if err != nil || v != 2 {
		t.Fatalf("cycle adding a populated type = %d, %v", v, err)
	}
	if rs := p.ReadState(); rs == nil {
		t.Fatalf("no read state")
	} else if extra, ok := rs.Engine.Type("Extra"); !ok || extra.Object.PopulatedCount() != 1 {
		t.Fatalf("the announced read state lacks the new type's record")
	}
	if got := logical(snapshotOf(t, pub, 2)); !strings.Contains(got, "Extra: (7)") {
		t.Fatalf("version 2:\n%s", got)
	}
	mustCycle(t, p, movies("c"))
	requireChain(t, pub, 1, 2, 3)
}

// PreviousOrdinals is what Java's PopulatedOrdinalListener reports during
// validation: nothing on a new delta chain or a state read from a snapshot
// alone, the previous state's ordinals once a delta was applied; and the
// previous state is released when the cycle completes.
func TestPreviousOrdinalsDuringValidation(t *testing.T) {
	for _, integrity := range []bool{true, false} {
		t.Run(fmt.Sprintf("integrity=%v", integrity), func(t *testing.T) {
			type seen struct{ populated, previous int }
			var got []seen
			var lastState *ReadState
			p := newTestProducer(t, NewInMemoryPublisher(), WithIntegrityCheck(integrity),
				WithNumStatesBetweenSnapshots(5),
				WithValidator(NamedValidator("v", func(_ context.Context, s *ReadState) error {
					got = append(got, seen{count(s.PopulatedOrdinals("Movie")), count(s.PreviousOrdinals("Movie"))})
					if prev, ok := s.Previous(); ok != (s.PreviousOrdinals("Movie") != nil) || (ok && prev == s.Engine) {
						t.Errorf("Previous() = %p, %v", prev, ok)
					}
					lastState = s
					return nil
				})))
			mustCycle(t, p, movies("a", "b"))
			mustCycle(t, p, movies("a", "b", "c"))
			mustCycle(t, p, movies("a"))
			want := []seen{{2, 0}, {3, 2}, {1, 3}}
			if !slices.Equal(got, want) {
				t.Fatalf("populated/previous counts %v, want %v", got, want)
			}
			if lastState.PreviousOrdinals("Movie") != nil {
				t.Fatal("previous state still held after the cycle")
			}
		})
	}
}

func count(words []uint64) int {
	n := 0
	for _, w := range words {
		n += bits.OnesCount64(w)
	}
	return n
}

// A cycle that fails validation after publishing withdraws its blobs from a
// publisher that is a Withdrawer, and leaves them with one that is not.
func TestFailedCycleWithdrawsPublishedBlobs(t *testing.T) {
	reject := NamedValidator("reject-b", func(_ context.Context, s *ReadState) error {
		if strings.Contains(logical(s.Engine), `"b"`) {
			return errors.New("b is not allowed")
		}
		return nil
	})
	for _, withdraw := range []bool{true, false} {
		mem := NewInMemoryPublisher()
		var pub Publisher = mem
		if !withdraw {
			pub = PublisherFunc(mem.Publish)
		}
		p := newTestProducer(t, pub, WithValidator(reject))
		mustCycle(t, p, movies("a"))
		if _, err := p.RunCycle(context.Background(), movies("a", "b")); err == nil {
			t.Fatal("the cycle with b did not fail")
		}
		mustCycle(t, p, movies("a", "c"))
		want := []string{"delta-1-3", "header-1", "header-3", "reversedelta-3-1", "snapshot-1", "snapshot-3"}
		if !withdraw {
			want = []string{"delta-1-2", "delta-1-3", "header-1", "header-2", "header-3", "reversedelta-2-1", "reversedelta-3-1", "snapshot-1", "snapshot-2", "snapshot-3"}
		}
		if got := mem.Names(); !slices.Equal(got, want) {
			t.Errorf("withdraw=%v: published %v, want %v", withdraw, got, want)
		}
	}
}
