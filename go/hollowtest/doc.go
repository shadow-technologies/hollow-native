// SPDX-License-Identifier: Apache-2.0

// Package hollowtest helps test code that reads Hollow data: it builds read
// states and consumers over in-memory blobs in a few lines, from Go structs.
// It is the Go counterpart of Java's hollow-test artifact.
//
// [ReadEngine] returns a read state holding some records, for a function
// that reads through a [read.Engine] or a generated API:
//
//	engine, err := hollowtest.ReadEngine(
//		Movie{ID: 1, Title: "The Matrix"},
//		Movie{ID: 2, Title: "Inception"},
//	)
//
// The records go through the same encoding a consumer reads (a snapshot is
// written and read back in memory), so a test sees what production would
// see. [RoundTrip] does the same for a write engine a test populated itself.
//
// A [Producer] publishes data sets as versions into memory, and
// [Producer.NewConsumer] returns a consumer over them, for code that follows
// a consumer: indexes, bindings of generated APIs, refresh listeners. The
// consumer moves only when the test refreshes it, so tests stay
// deterministic:
//
//	p, err := hollowtest.NewProducer()
//	v1, err := p.Publish(ctx, movies...)
//	v2, err := p.Publish(ctx, updatedMovies...)
//	c, err := p.NewConsumer()
//	err = c.RefreshTo(ctx, v1) // or c.Refresh(ctx) for the latest version
//
// Records are structs (or pointers to structs) mapped as [write.AddStruct]
// maps them, or [*write.FlatRecord] values; a data set can mix types, which
// are registered as their first record is added. [Records] passes a slice
// of structs as records: p.Publish(ctx, hollowtest.Records(movies)...).
//
// # Coming from Java
//
//	Java (hollow-test)                    Go
//	HollowReadStateEngineBuilder          ReadEngine
//	StateEngineRoundTripper               RoundTrip
//	TestHollowConsumer, TestBlobRetriever Producer, Producer.NewConsumer
//	TestAnnouncementWatcher               the consumer of Producer.NewConsumer
//	HollowWriteStateEngineBuilder         write.New with write.AddStruct
//
// # Concurrency
//
// [ReadEngine] and [RoundTrip] may be called from any number of goroutines
// (RoundTrip only while nothing else uses its engine). A [Producer] is safe
// for concurrent use: its cycles run one at a time.
package hollowtest
