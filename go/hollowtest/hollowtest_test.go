// SPDX-License-Identifier: Apache-2.0

package hollowtest_test

import (
	"context"
	"errors"
	"strings"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/hollowtest"
	"github.com/shadow-technologies/hollow-native/go/producer"
	"github.com/shadow-technologies/hollow-native/go/write"
)

type Actor struct {
	Name string `hollow:"name"`
}

type Film struct {
	ID   int64   `hollow:"id,key"`
	Cast []Actor `hollow:"cast"`
}

func TestReadEngineMixesTypesAndFlatRecords(t *testing.T) {
	w := write.New()
	flat, err := write.FlatRecordFromStruct(w, Movie{ID: 9, Title: "Heat", Year: 1995})
	if err != nil {
		t.Fatal(err)
	}
	engine, err := hollowtest.ReadEngine(
		Film{ID: 1, Cast: []Actor{{Name: "a"}, {Name: "b"}}},
		&Film{ID: 2},
		flat,
	)
	if err != nil {
		t.Fatal(err)
	}
	for name, want := range map[string]int{"Film": 2, "Actor": 2, "Movie": 1} {
		typ, ok := engine.Type(name)
		if !ok || typ.Object.PopulatedCount() != want {
			t.Errorf("type %s: %v records, want %d", name, typ.Object, want)
		}
	}
}

func TestReadEngineNamesTheRecordItCannotAdd(t *testing.T) {
	_, err := hollowtest.ReadEngine(Movie{ID: 1}, 42)
	if err == nil || !strings.Contains(err.Error(), "record 1 (int)") {
		t.Fatalf("err = %v, want one naming record 1 (int)", err)
	}
	if _, err := hollowtest.ReadEngine(); err != nil {
		t.Errorf("an empty state: %v", err)
	}
}

func TestProducerAndConsumer(t *testing.T) {
	ctx := context.Background()
	p, err := hollowtest.NewProducer()
	if err != nil {
		t.Fatal(err)
	}
	if p.Latest() != producer.VersionNone {
		t.Fatalf("Latest before publishing = %d", p.Latest())
	}
	c, err := p.NewConsumer() // before anything is published
	if err != nil {
		t.Fatal(err)
	}
	v1, err := p.Publish(ctx, Movie{ID: 1, Title: "a"})
	if err != nil {
		t.Fatal(err)
	}
	same, err := p.Publish(ctx, Movie{ID: 1, Title: "a"})
	if err != nil || same != v1 {
		t.Fatalf("an unchanged cycle published %d, %v; want %d", same, err, v1)
	}
	v2, err := p.Publish(ctx, Movie{ID: 2, Title: "b"}, Movie{ID: 3, Title: "c"})
	if err != nil {
		t.Fatal(err)
	}
	if v2 <= v1 || p.Latest() != v2 {
		t.Fatalf("versions %d then %d, latest %d", v1, v2, p.Latest())
	}
	if err := c.Refresh(ctx); err != nil {
		t.Fatal(err)
	}
	if c.Version() != v2 {
		t.Fatalf("consumer at %d after Refresh, want %d", c.Version(), v2)
	}
	if err := c.RefreshTo(ctx, v1); err != nil {
		t.Fatal(err)
	}
	movies, _ := c.Engine().Type("Movie")
	if c.Version() != v1 || movies.Object.PopulatedCount() != 1 {
		t.Fatalf("consumer at %d with %d movies, want %d with 1", c.Version(), movies.Object.PopulatedCount(), v1)
	}
}

func TestProducerOptionsAndFailedCycles(t *testing.T) {
	ctx := context.Background()
	reject := errors.New("no movie 13")
	p, err := hollowtest.NewProducer(producer.WithValidator(producer.NamedValidator("no-13", func(_ context.Context, s *producer.ReadState) error {
		movies, _ := s.Engine.Type("Movie")
		if _, ok := movies.Object.ReadLong(0, "id"); ok && movies.Object.PopulatedCount() == 1 {
			if id, _ := movies.Object.ReadLong(0, "id"); id == 13 {
				return reject
			}
		}
		return nil
	})))
	if err != nil {
		t.Fatal(err)
	}
	if _, err := p.Publish(ctx, Movie{ID: 13}); !errors.Is(err, reject) {
		t.Fatalf("Publish of a state the validator rejects: err = %v", err)
	}
	if p.Latest() != producer.VersionNone {
		t.Errorf("a rejected state was announced: %d", p.Latest())
	}
	if _, err := p.Publish(ctx, Movie{ID: 1}); err != nil {
		t.Fatalf("the next cycle: %v", err)
	}
	if p.Producer() == nil || p.Retriever() == nil {
		t.Error("Producer() and Retriever() must not be nil")
	}
}
