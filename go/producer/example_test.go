// SPDX-License-Identifier: Apache-2.0

package producer_test

import (
	"context"
	"errors"
	"fmt"

	"github.com/shadow-technologies/hollow-native/go/consumer"
	"github.com/shadow-technologies/hollow-native/go/producer"
	"github.com/shadow-technologies/hollow-native/go/write"
)

type Movie struct {
	ID    int64  `hollow:"id,key"`
	Title string `hollow:"title,inline"`
	Year  int32  `hollow:"year"`
}

// counter mints versions 1, 2, 3, ... so that the examples' output does not
// depend on the clock, as the default minter's does.
func counter() producer.Option {
	var version int64
	return producer.WithVersionMinter(producer.VersionMinterFunc(func() int64 {
		version++
		return version
	}))
}

// A producer publishing two versions of a data set. Each cycle adds the
// complete state; the producer derives the deltas.
func Example() {
	ctx := context.Background()
	publisher := producer.NewInMemoryPublisher()
	announcer := &producer.InMemoryAnnouncer{}
	p, err := producer.New(publisher,
		producer.WithAnnouncer(announcer),
		producer.WithBlobStager(producer.NewInMemoryBlobStager()),
		counter())
	if err != nil {
		panic(err)
	}
	if err := p.InitializeDataModelFromStructs(Movie{}); err != nil {
		panic(err)
	}

	publish := func(movies ...Movie) int64 {
		version, err := p.RunCycle(ctx, func(state *producer.WriteState) error {
			for _, m := range movies {
				if _, err := state.Add(m); err != nil {
					return err
				}
			}
			return nil
		})
		if err != nil {
			panic(err)
		}
		return version
	}
	fmt.Println(publish(Movie{1, "The Matrix", 1999}, Movie{2, "Heat", 1995}))
	fmt.Println(publish(Movie{1, "The Matrix", 1999}, Movie{3, "Inception", 2010}))
	// The same state again publishes nothing.
	fmt.Println(publish(Movie{1, "The Matrix", 1999}, Movie{3, "Inception", 2010}))

	fmt.Println(announcer.Latest())
	fmt.Println(publisher.Names())
	// Output:
	// 1
	// 2
	// 2
	// 2
	// [delta-1-2 header-1 header-2 reversedelta-2-1 snapshot-1 snapshot-2]
}

// A validator that fails a cycle keeps the state from being announced. The
// producer stays at the last good version, and the next cycle continues from
// there.
func ExampleNamedValidator() {
	notEmpty := producer.NamedValidator("not-empty", func(_ context.Context, s *producer.ReadState) error {
		if s.PopulatedOrdinals("Movie").Len() == 0 {
			return errors.New("no movies")
		}
		return nil
	})
	p, err := producer.New(producer.NewInMemoryPublisher(),
		producer.WithValidator(notEmpty),
		producer.WithBlobStager(producer.NewInMemoryBlobStager()),
		counter())
	if err != nil {
		panic(err)
	}
	if err := p.InitializeDataModelFromStructs(Movie{}); err != nil {
		panic(err)
	}
	version, err := p.RunCycle(context.Background(), func(state *producer.WriteState) error {
		_, err := state.Add(Movie{1, "The Matrix", 1999})
		return err
	})
	fmt.Println(version, err)

	_, err = p.RunCycle(context.Background(), func(state *producer.WriteState) error {
		return nil // an empty state
	})
	var failed *producer.ValidationStatusError
	if errors.As(err, &failed) {
		for _, r := range failed.Status.Results {
			fmt.Println(r.Name, r.Type, r.Message)
		}
	}
	fmt.Println(p.LastVersion())
	// Output:
	// 1 <nil>
	// not-empty FAILED no movies
	// 1
}

// countLimit is a validator with its own type, which reports details with
// its result.
type countLimit struct{ max int }

func (v countLimit) Name() string { return "count-limit" }

func (v countLimit) Validate(_ context.Context, s *producer.ReadState) producer.ValidationResult {
	n := s.PopulatedOrdinals("Movie").Len()
	result := producer.NewValidationResult(v.Name()).Detail("count", n).Detail("max", v.max)
	if n > v.max {
		return result.Failed("too many movies")
	}
	return result.Passed()
}

// A Validator implemented by a type. Its result is reported to validation
// listeners, and in the cycle's error when it fails.
func ExampleValidator() {
	p, err := producer.New(producer.NewInMemoryPublisher(),
		producer.WithValidator(countLimit{max: 1}),
		producer.WithBlobStager(producer.NewInMemoryBlobStager()),
		counter())
	if err != nil {
		panic(err)
	}
	_, err = p.RunCycle(context.Background(), func(state *producer.WriteState) error {
		for _, m := range []Movie{{1, "The Matrix", 1999}, {2, "Heat", 1995}} {
			if _, err := state.Add(m); err != nil {
				return err
			}
		}
		return nil
	})
	var failed *producer.ValidationStatusError
	if errors.As(err, &failed) {
		r := failed.Status.Results[0]
		fmt.Println(r.Name, r.Type, r.Message, r.Details)
	}
	// Output:
	// count-limit FAILED too many movies map[count:2 max:1]
}

// An incremental producer is given changes by primary key; every other
// record of the previous state carries over.
func ExampleIncremental() {
	ctx := context.Background()
	publisher := producer.NewInMemoryPublisher()
	inc, err := producer.NewIncremental(publisher,
		producer.WithBlobStager(producer.NewInMemoryBlobStager()),
		counter())
	if err != nil {
		panic(err)
	}
	if err := inc.InitializeDataModelFromStructs(Movie{}); err != nil {
		panic(err)
	}
	_, err = inc.RunIncrementalCycle(ctx, func(s *producer.IncrementalWriteState) error {
		for _, m := range []Movie{{1, "The Matrix", 1999}, {2, "Heat", 1995}} {
			if err := s.AddOrModify(m); err != nil {
				return err
			}
		}
		return nil
	})
	if err != nil {
		panic(err)
	}
	version, err := inc.RunIncrementalCycle(ctx, func(s *producer.IncrementalWriteState) error {
		if err := s.AddOrModify(Movie{3, "Inception", 2010}); err != nil {
			return err
		}
		return s.DeleteKey(write.RecordKey{Type: "Movie", Key: []any{int64(2)}})
	})
	if err != nil {
		panic(err)
	}

	state := inc.ReadState()
	movies, _ := state.Engine.Type("Movie")
	for o := range movies.Object.Ordinals() {
		title, _ := movies.Object.ReadString(o, "title")
		fmt.Println(version, title)
	}
	// Output:
	// 2 The Matrix
	// 2 Inception
}

// A producer that restarts continues the delta chain from the blob store,
// so consumers keep following deltas instead of loading a new snapshot.
func ExampleProducer_Restore() {
	ctx := context.Background()
	publisher := producer.NewInMemoryPublisher()
	announcer := &producer.InMemoryAnnouncer{}
	add := func(state *producer.WriteState) error {
		_, err := state.Add(Movie{1, "The Matrix", 1999})
		return err
	}

	first, _ := producer.New(publisher, producer.WithAnnouncer(announcer),
		producer.WithBlobStager(producer.NewInMemoryBlobStager()),
		producer.WithVersionMinter(producer.VersionMinterFunc(func() int64 { return 10 })))
	if _, err := first.RunCycle(ctx, add); err != nil {
		panic(err)
	}

	// Later, in a new process:
	second, _ := producer.New(publisher, producer.WithAnnouncer(announcer),
		producer.WithBlobStager(producer.NewInMemoryBlobStager()),
		producer.WithVersionMinter(producer.VersionMinterFunc(func() int64 { return 11 })))
	if err := second.InitializeDataModelFromStructs(Movie{}); err != nil {
		panic(err)
	}
	if err := second.Restore(ctx, announcer.Latest(), publisher.Retriever()); err != nil {
		panic(err)
	}
	_, err := second.RunCycle(ctx, func(state *producer.WriteState) error {
		if err := add(state); err != nil {
			return err
		}
		_, err := state.Add(Movie{2, "Heat", 1995})
		return err
	})
	if err != nil {
		panic(err)
	}
	_, ok := publisher.Delta(10, 11)
	fmt.Println(second.LastVersion(), ok)
	// Output:
	// 11 true
}

// InMemoryPublisher.Retriever connects a consumer to what a producer
// published, for tests.
func ExampleInMemoryPublisher_Retriever() {
	ctx := context.Background()
	publisher := producer.NewInMemoryPublisher()
	p, _ := producer.New(publisher, producer.WithBlobStager(producer.NewInMemoryBlobStager()), counter())
	version, err := p.RunCycle(ctx, func(state *producer.WriteState) error {
		_, err := state.Add(Movie{1, "The Matrix", 1999})
		return err
	})
	if err != nil {
		panic(err)
	}

	c, err := consumer.New(publisher.Retriever())
	if err != nil {
		panic(err)
	}
	if err := c.RefreshTo(ctx, version); err != nil {
		panic(err)
	}
	movies, _ := c.Engine().Type("Movie")
	fmt.Println(c.Version(), movies.Object.PopulatedCount())
	// Output:
	// 1 1
}
