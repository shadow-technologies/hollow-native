// SPDX-License-Identifier: Apache-2.0

package producer

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/checksum"
	"github.com/shadow-technologies/hollow-native/go/consumer"
	"github.com/shadow-technologies/hollow-native/go/write"
)

func TestSchemaChangePublishesSnapshotBetweenScheduledSnapshots(t *testing.T) {
	for _, integrity := range []bool{true, false} {
		t.Run(fmt.Sprintf("integrity=%v", integrity), func(t *testing.T) {
			pub := NewInMemoryPublisher()
			p := newTestProducer(t, pub, WithIntegrityCheck(integrity), WithNumStatesBetweenSnapshots(4))
			mustCycle(t, p, movies("a"))
			if err := p.InitializeDataModel(must(schemaObject("Extra"))); err != nil {
				t.Fatal(err)
			}
			if err := p.Restore(context.Background(), 1, pub.Retriever()); err != nil {
				t.Fatal(err)
			}
			mustCycle(t, p, func(s *WriteState) error {
				if _, err := s.Engine().Add("Extra", write.Record{"id": int64(7)}); err != nil {
					return err
				}
				return movies("a")(s)
			})
			restored := newTestProducer(t, pub)
			if err := restored.InitializeDataModel(must(schemaObject("Extra"))); err != nil {
				t.Fatal(err)
			}
			if err := restored.Restore(context.Background(), 2, pub.Retriever()); err != nil {
				t.Fatal(err)
			}
			if restored.ReadState().PopulatedOrdinals("Extra").Len() != 1 {
				t.Fatalf("restore lost the new type: %v", pub.Names())
			}
		})
	}
}

// Restore loads a version through a consumer of the blob store, so it works
// for a version without a snapshot of its own, and the next cycle publishes
// a delta from it.
func TestRestoreFromBlobRetriever(t *testing.T) {
	ctx := context.Background()
	dir := t.TempDir()
	pub, err := NewFilesystemPublisher(dir)
	if err != nil {
		t.Fatal(err)
	}
	p := newTestProducer(t, pub, WithNumStatesBetweenSnapshots(5), WithIntegrityCheck(false))
	mustCycle(t, p, movies("a"))
	mustCycle(t, p, movies("a", "b"))
	mustCycle(t, p, movies("a", "b", "c"))
	retriever := consumer.FilesystemRetriever{Root: dir}
	if b, _, _ := retriever.SnapshotBlob(ctx, 3); b.ToVersion == 3 {
		t.Fatal("version 3 has a snapshot; the test needs one without")
	}

	var rec recorder
	restored := newTestProducer(t, pub, WithListener(&rec))
	restored.minter = VersionMinterFunc(func() int64 { return 4 })
	if err := restored.Restore(ctx, 3, retriever); err != nil {
		t.Fatal(err)
	}
	if restored.LastVersion() != 3 {
		t.Fatalf("restored version %d", restored.LastVersion())
	}
	if !strings.Contains(strings.Join(rec.events, "\n"), "restoreComplete 3 ok=true") {
		t.Errorf("restore events %v", rec.events)
	}
	if v := mustCycle(t, restored, movies("a", "b", "c", "d")); v != 4 {
		t.Fatalf("cycle after restore published %d", v)
	}
	c, err := consumer.New(retriever)
	if err != nil {
		t.Fatal(err)
	}
	if err := c.RefreshTo(ctx, 1); err != nil {
		t.Fatal(err)
	}
	if err := c.RefreshTo(ctx, 4); err != nil || c.Version() != 4 {
		t.Fatalf("refresh along delta-3-4: %v, at %d", err, c.Version())
	}

	// A version the store does not reach is an error, not a quieter restore.
	other := newTestProducer(t, pub)
	if err := other.Restore(ctx, 99, consumer.FilesystemRetriever{Root: t.TempDir()}); err == nil {
		t.Fatal("restoring from an empty store succeeded")
	}
	if err := other.Restore(ctx, VersionNone, retriever); err != nil || other.LastVersion() != VersionNone {
		t.Fatalf("restoring VersionNone: %v, at %d", err, other.LastVersion())
	}
}

// A consumer's engine can be handed to RestoreState: the producer's cycles
// (with the integrity check, which applies deltas to its current state)
// leave the consumer's state unchanged, and the consumer keeps refreshing.
func TestRestoreStateFromConsumerEngine(t *testing.T) {
	ctx := context.Background()
	dir := t.TempDir()
	pub, err := NewFilesystemPublisher(dir)
	if err != nil {
		t.Fatal(err)
	}
	p := newTestProducer(t, pub)
	mustCycle(t, p, movies("a"))
	mustCycle(t, p, movies("a", "b"))
	c, err := consumer.New(consumer.FilesystemRetriever{Root: dir})
	if err != nil {
		t.Fatal(err)
	}
	if err := c.RefreshTo(ctx, 2); err != nil {
		t.Fatal(err)
	}
	held := c.Engine()
	before := checksum.ForEngine(held)

	restored := newTestProducer(t, pub)
	next := int64(2)
	restored.minter = VersionMinterFunc(func() int64 { next++; return next })
	state := c.Engine()
	if err := restored.RestoreState(2, &state); err != nil {
		t.Fatal(err)
	}
	mustCycle(t, restored, movies("a", "b", "c"))
	mustCycle(t, restored, movies("b", "c"))
	if after := checksum.ForEngine(state); after != before {
		t.Fatalf("RestoreState changed the supplied engine: checksum %d, was %d", after, before)
	}
	if after := checksum.ForEngine(held); after != before {
		t.Fatalf("the consumer's state changed under the producer: checksum %d, was %d", after, before)
	}
	if err := c.RefreshTo(ctx, 4); err != nil || c.Version() != 4 {
		t.Fatalf("consumer refresh after the restore: %v, at %d", err, c.Version())
	}
	engine := c.Engine()
	data, err := os.ReadFile(filepath.Join(dir, "snapshot-4"))
	if err != nil {
		t.Fatal(err)
	}
	if got, want := logical(&engine), logical(readSnapshot(t, data)); got != want {
		t.Fatalf("consumer at 4:\n%s\nsnapshot 4:\n%s", got, want)
	}
}
