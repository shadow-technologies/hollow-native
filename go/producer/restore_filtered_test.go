// SPDX-License-Identifier: Apache-2.0

package producer

import (
	"bytes"
	"context"
	"errors"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/consumer"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// A state read with a type filter lacks records the published state holds.
// Restored from it, a producer would publish a delta that adds the records
// of a left-out type again from ordinal 0 and removes none of the old ones;
// Java applies such a delta by keeping the old record's bytes and appending
// the new ones. The restore must refuse the state.
func TestRestoreStateRefusesFilteredState(t *testing.T) {
	pub := NewInMemoryPublisher()
	p := newTestProducer(t, pub)
	mustCycle(t, p, movies("a", "b", "c"))
	data, ok := pub.Snapshot(1)
	if !ok {
		t.Fatalf("snapshot 1 not published; have %v", pub.Names())
	}
	for name, filter := range map[string]read.Filter{
		"a type left out":  read.IncludeTypes("Movie"),
		"a field left out": read.IncludeFields("Movie", "id"),
	} {
		t.Run(name, func(t *testing.T) {
			state, err := read.ReadSnapshotWithFilter(bytes.NewReader(data), filter)
			if err != nil {
				t.Fatal(err)
			}
			if !state.Filtered() {
				t.Fatal("Filtered() = false for a state read with a filter that leaves something out")
			}
			restored := newTestProducer(t, pub)
			if err := restored.RestoreState(1, &state); !errors.Is(err, write.ErrFilteredState) {
				t.Fatalf("RestoreState() error = %v, want one wrapping write.ErrFilteredState", err)
			}
			inc, err := NewIncremental(pub, WithBlobStager(NewInMemoryBlobStager()))
			if err != nil {
				t.Fatal(err)
			}
			if err := inc.RestoreState(1, &state); !errors.Is(err, write.ErrFilteredState) {
				t.Fatalf("Incremental.RestoreState() error = %v, want one wrapping write.ErrFilteredState", err)
			}
			if _, err := write.RestoreFromRead(state); !errors.Is(err, write.ErrFilteredState) {
				t.Fatalf("write.RestoreFromRead() error = %v, want write.ErrFilteredState", err)
			}
		})
	}

	// A filter that leaves nothing out, and a state that stays whole
	// through a delta, restore as before.
	whole, err := read.ReadSnapshotWithFilter(bytes.NewReader(data), read.IncludeTypes("Movie", "String"))
	if err != nil {
		t.Fatal(err)
	}
	if whole.Filtered() {
		t.Fatal("Filtered() = true for a state read with a filter that keeps everything")
	}
	if err := newTestProducer(t, pub).RestoreState(1, &whole); err != nil {
		t.Fatalf("RestoreState() of a whole state: %v", err)
	}
}

// The state of a consumer that reads with a type filter is refused too.
func TestRestoreStateRefusesFilteredConsumerState(t *testing.T) {
	pub := NewInMemoryPublisher()
	p := newTestProducer(t, pub)
	mustCycle(t, p, movies("a", "b"))
	mustCycle(t, p, movies("b", "c"))
	c, err := consumer.New(pub.Retriever(), consumer.WithTypeFilter(read.IncludeTypes("Movie")))
	if err != nil {
		t.Fatal(err)
	}
	if err := c.RefreshTo(context.Background(), 2); err != nil {
		t.Fatal(err)
	}
	state := c.Engine()
	if err := newTestProducer(t, pub).RestoreState(2, &state); !errors.Is(err, write.ErrFilteredState) {
		t.Fatalf("RestoreState() error = %v, want one wrapping write.ErrFilteredState", err)
	}
}

// Filtered survives the deltas applied to the engine.
func TestFilteredStateStaysFilteredThroughDeltas(t *testing.T) {
	pub := NewInMemoryPublisher()
	p := newTestProducer(t, pub)
	mustCycle(t, p, movies("a", "b"))
	mustCycle(t, p, movies("a", "b", "c"))
	data, _ := pub.Snapshot(1)
	state, err := read.ReadSnapshotWithFilter(bytes.NewReader(data), read.IncludeTypes("Movie"))
	if err != nil {
		t.Fatal(err)
	}
	delta, ok := pub.Delta(1, 2)
	applyDelta(t, &state, delta, ok, "delta 1-2")
	if !state.Filtered() {
		t.Fatal("Filtered() = false after a delta was applied to a filtered state")
	}
	if err := newTestProducer(t, pub).RestoreState(2, &state); !errors.Is(err, write.ErrFilteredState) {
		t.Fatalf("RestoreState() error = %v, want one wrapping write.ErrFilteredState", err)
	}
}
