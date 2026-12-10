// SPDX-License-Identifier: Apache-2.0

// Package producer runs Hollow producer cycles: it turns each new version of
// a data set into blobs, checks and validates them, publishes them to a blob
// store and announces the version to consumers. It is the Go counterpart of
// Java's HollowProducer.
//
// # Starting points
//
// [New] creates a [Producer] that publishes through a [Publisher], with
// [Option] values for everything else: [WithAnnouncer], [WithValidator],
// [WithNumStatesBetweenSnapshots] and so on. Register the data model once,
// from Go struct types with [Producer.InitializeDataModelFromStructs] or
// from schemas with [Producer.InitializeDataModel], then call
// [Producer.RunCycle] whenever the data changes, giving it a function that
// adds the complete new state to a [WriteState]:
//
//	p, err := producer.New(publisher, producer.WithAnnouncer(announcer))
//	...
//	version, err := p.RunCycle(ctx, func(state *producer.WriteState) error {
//		for _, movie := range movies {
//			if _, err := state.Add(movie); err != nil {
//				return err
//			}
//		}
//		return nil
//	})
//
// An [Incremental] producer is given changes, keyed by primary key, instead
// of complete states (Java's HollowProducer.Incremental): see
// [Incremental.RunIncrementalCycle] and [IncrementalWriteState].
//
// A producer that restarts continues the delta chain it published before
// with [Producer.Restore], which loads a published version (normally the
// last announced one) from the blob store, so that consumers keep applying
// deltas rather than loading a new snapshot.
//
// # A cycle
//
// [Producer.RunCycle] mints a version ([VersionMinter]) and runs the
// cycle's stages in order:
//
//  1. Populate: the callback adds every record of the new state. If the
//     state equals the previous one, the cycle ends here and publishes
//     nothing.
//  2. Publish: the producer writes a header blob, the delta and reverse
//     delta from the previous state, and a snapshot when one is due, stages
//     each ([BlobStager]) and hands it to the [Publisher].
//  3. Integrity check: it reads the new state back from its snapshot and
//     checks, by checksum, that the delta takes the previous state to it and
//     the reverse delta takes it back ([WithIntegrityCheck]).
//  4. Validation: each [Validator] checks the new state.
//  5. Announcement: the [Announcer] makes the version available.
//
// A failure at any stage fails the cycle: the producer returns to the last
// announced state, and the next cycle continues the delta chain from there.
// When the cycle failed before its announcement and the publisher is a
// [Withdrawer], the blobs it published are withdrawn. [Producer.RunCompactionCycle] publishes the same data
// with the ordinal holes of removed records filled.
//
// # Hollow concepts
//
//   - A version is a number that identifies a state; versions increase from
//     cycle to cycle.
//   - A blob store holds the published blobs: snapshots (whole states),
//     deltas and reverse deltas (between consecutive states) and headers.
//     [FilesystemPublisher] writes Hollow's standard filesystem layout, and
//     [InMemoryPublisher] keeps blobs in memory for tests.
//   - A delta chain is the sequence of states consumers move along with
//     deltas. It starts with a snapshot, and every state of it has a delta
//     from the previous one; [WithNumStatesBetweenSnapshots] makes snapshots
//     less frequent.
//   - An announcement tells consumers which version is the latest.
//     [FilesystemAnnouncer] writes the announced.version file consumers of
//     the filesystem layout watch.
//   - A validator checks a state before it is announced. Package
//     [github.com/shadow-technologies/hollow-native/go/producer/validation]
//     has the validators Java ships, such as duplicate primary key
//     detection.
//
// # Listeners
//
// A listener passed to [WithListener] or [Producer.AddListener] implements
// one or more of the listener interfaces ([CycleListener],
// [PopulateListener], [PublishListener], [IntegrityCheckListener],
// [ValidationStatusListener], [AnnouncementListener], [RestoreListener],
// [DataModelInitializationListener], [IncrementalPopulateListener]) and
// receives the events of those it implements, as Java's producer listeners
// do. Listener callbacks run synchronously on the cycle's goroutine, so a
// slow listener slows the cycle. A [MetricsCollector] receives the
// producer's [Metrics] after every cycle.
//
// # Related packages
//
// The producer drives a write engine of package
// [github.com/shadow-technologies/hollow-native/go/write]
// ([Producer.WriteEngine]); the struct mapping of [WriteState.Add] is
// write.AddStruct's. The states it checks and validates are engines of
// package [github.com/shadow-technologies/hollow-native/go/read]. Consumers
// of package [github.com/shadow-technologies/hollow-native/go/consumer] read
// what it publishes; [InMemoryPublisher.Retriever] connects the two in
// tests.
//
// # Concurrency
//
// A [Producer] and an [Incremental] are safe for use by several goroutines:
// cycles, restores and compactions run one at a time, and a call waits for
// the one in progress. Within a cycle, the populate callback may add records
// from any number of goroutines (see [WriteState]); they must all have
// finished when it returns. Validators and listeners are called from the
// cycle's goroutine, one at a time, and must not keep the [ReadState] they
// are given beyond the call.
//
// # Coming from Java
//
//	Java                                     Go
//	HollowProducer, HollowProducer.Builder   Producer, New with Option values
//	HollowProducer.Incremental               Incremental
//	producer.runCycle(state -> ...)          Producer.RunCycle
//	WriteState, ReadState                    WriteState, ReadState
//	Publisher, Announcer, BlobStager         Publisher, Announcer, BlobStager
//	HollowFilesystemPublisher, ...Announcer  FilesystemPublisher, FilesystemAnnouncer
//	VersionMinter, VersionMinterWithCounter  VersionMinter, VersionMinterWithCounter
//	ValidatorListener, ValidationResult      Validator, ValidationResult
//	HollowProducerListener and friends       CycleListener, PublishListener, ...
//	HollowProducerMetrics                    Metrics
//
// Two differences matter in practice. A failed cycle's blobs are withdrawn
// when the publisher supports it, where Java leaves them in the blob store
// (see [Withdrawer]). And [Producer.Restore] fails unless the blob store
// reaches the requested version exactly, where Java restores the nearest
// version below it.
package producer
