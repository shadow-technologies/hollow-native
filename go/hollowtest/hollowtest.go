// SPDX-License-Identifier: Apache-2.0

package hollowtest

import (
	"bytes"
	"context"
	"fmt"

	"github.com/shadow-technologies/hollow-native/go/consumer"
	"github.com/shadow-technologies/hollow-native/go/producer"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// ReadEngine returns a read state holding records (Java's
// HollowReadStateEngineBuilder): they are added to a new write engine,
// whose snapshot is then written and read back in memory. A record is a
// struct, or a pointer to one, mapped as [write.AddStruct] maps it, or a
// [*write.FlatRecord]. It returns an error naming the record that could not
// be added.
func ReadEngine(records ...any) (read.Engine, error) {
	w := write.New()
	if err := addAll(w, records); err != nil {
		return read.Engine{}, err
	}
	return RoundTrip(w)
}

// Records returns values as records for [ReadEngine] and [Producer.Publish],
// which take a list of any: a data set kept as a slice of one struct type,
// say []Movie, is passed as hollowtest.Records(movies)...
func Records[T any](values []T) []any {
	records := make([]any, len(values))
	for i, v := range values {
		records[i] = v
	}
	return records
}

// RoundTrip writes the snapshot of a write engine's current state and reads
// it back (Java's StateEngineRoundTripper.roundTripSnapshot). The write
// engine has then written its cycle's blob: it accepts records again after
// [write.Engine.PrepareForNextCycle].
func RoundTrip(w *write.Engine) (read.Engine, error) {
	var snapshot bytes.Buffer
	if err := w.WriteSnapshot(&snapshot); err != nil {
		return read.Engine{}, fmt.Errorf("hollowtest: write snapshot: %w", err)
	}
	engine, err := read.ReadSnapshot(&snapshot)
	if err != nil {
		return read.Engine{}, fmt.Errorf("hollowtest: read snapshot: %w", err)
	}
	return engine, nil
}

// addAll adds every record to w.
func addAll(w *write.Engine, records []any) error {
	for i, record := range records {
		var err error
		if flat, ok := record.(*write.FlatRecord); ok {
			_, err = w.AddFlatRecord(flat)
		} else {
			_, err = write.AddStruct(w, record)
		}
		if err != nil {
			return fmt.Errorf("hollowtest: add record %d (%T): %w", i, record, err)
		}
	}
	return nil
}

// Producer publishes test data sets as versions into memory, and creates
// consumers that read them (Java's TestHollowConsumer with its
// TestBlobRetriever and TestAnnouncementWatcher). It runs a real
// [producer.Producer] over a [producer.InMemoryPublisher], so the blobs,
// the deltas between versions and the announcements are those a producer
// publishes in production.
type Producer struct {
	producer  *producer.Producer
	publisher *producer.InMemoryPublisher
	announcer *producer.InMemoryAnnouncer
}

// NewProducer returns a producer that publishes into memory. opts configure
// the underlying producer.Producer (validators, listeners, a version
// minter, ...); it announces to an in-memory announcer unless opts set
// another with producer.WithAnnouncer, in which case [Producer.Latest]
// stays at producer.VersionNone and consumers must be refreshed to a
// version.
func NewProducer(opts ...producer.Option) (*Producer, error) {
	p := &Producer{publisher: producer.NewInMemoryPublisher(), announcer: &producer.InMemoryAnnouncer{}}
	opts = append([]producer.Option{producer.WithAnnouncer(p.announcer)}, opts...)
	inner, err := producer.New(p.publisher, opts...)
	if err != nil {
		return nil, fmt.Errorf("hollowtest: %w", err)
	}
	p.producer = inner
	return p, nil
}

// Publish runs a producer cycle whose state is records, and returns the
// version it published. Records are given as to [ReadEngine]; a record not
// given again is removed from the next version. As with any producer, a
// cycle whose state equals the previous one publishes nothing and returns
// the previous version.
func (p *Producer) Publish(ctx context.Context, records ...any) (int64, error) {
	version, err := p.producer.RunCycle(ctx, func(state *producer.WriteState) error {
		return addAll(state.Engine(), records)
	})
	if err != nil {
		return producer.VersionNone, fmt.Errorf("hollowtest: publish: %w", err)
	}
	return version, nil
}

// Producer returns the underlying producer, for tests that need more than
// Publish, such as incremental or compaction cycles.
func (p *Producer) Producer() *producer.Producer { return p.producer }

// Retriever returns a consumer.BlobRetriever over the blobs published so
// far and later.
func (p *Producer) Retriever() consumer.BlobRetriever { return p.publisher.Retriever() }

// Latest returns the last version announced, or producer.VersionNone.
func (p *Producer) Latest() int64 { return p.announcer.Latest() }

// NewConsumer returns a consumer of the versions this producer publishes,
// before and after the call. It is not refreshed yet: call RefreshTo with a
// version Publish returned, or Refresh for the latest announced version. It
// never refreshes on its own. opts configure the consumer; an announcement
// watcher among them replaces the producer's.
func (p *Producer) NewConsumer(opts ...consumer.Option) (*consumer.Consumer, error) {
	opts = append([]consumer.Option{consumer.WithAnnouncementWatcher(announcementWatcher{p.announcer})}, opts...)
	c, err := consumer.New(p.Retriever(), opts...)
	if err != nil {
		return nil, fmt.Errorf("hollowtest: %w", err)
	}
	return c, nil
}

// announcementWatcher reports what an in-memory announcer announced, without
// subscribing consumers to it.
type announcementWatcher struct{ announcer *producer.InMemoryAnnouncer }

func (w announcementWatcher) Latest(ctx context.Context) (int64, error) {
	if err := ctx.Err(); err != nil {
		return consumer.NoAnnouncementAvailable, err
	}
	if v := w.announcer.Latest(); v != producer.VersionNone {
		return v, nil
	}
	return consumer.NoAnnouncementAvailable, nil
}
