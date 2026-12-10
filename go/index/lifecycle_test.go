// SPDX-License-Identifier: Apache-2.0

package index

import (
	"bytes"
	"context"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/consumer"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

func TestPrimaryKeyListenForDeltaUpdates(t *testing.T) {
	retriever := newLifecycleFixtureRetriever(t)
	c, err := consumer.New(retriever)
	if err != nil {
		t.Fatalf("consumer.New() error = %v", err)
	}
	if err := c.RefreshTo(context.Background(), 1); err != nil {
		t.Fatalf("RefreshTo(1) error = %v", err)
	}
	idx, err := NewPrimaryKey(c.Engine(), "Movie")
	if err != nil {
		t.Fatalf("NewPrimaryKey() error = %v", err)
	}
	if _, ok := idx.Find(int64(8)); ok {
		t.Fatalf("Find(8) before delta = true, want false")
	}
	if err := idx.ListenForDeltaUpdates(c); err != nil {
		t.Fatalf("ListenForDeltaUpdates() error = %v", err)
	}
	if err := c.RefreshTo(context.Background(), 2); err != nil {
		t.Fatalf("RefreshTo(2) error = %v", err)
	}
	if ordinal, ok := idx.Find(int64(8)); !ok || ordinal != 1 {
		t.Fatalf("Find(8) after delta = %d/%v, want 1/true", ordinal, ok)
	}
	if err := idx.LifecycleError(); err != nil {
		t.Fatalf("LifecycleError() = %v, want nil", err)
	}
	idx.DetachFromDeltaUpdates()
	if err := c.RefreshTo(context.Background(), 3); err != nil {
		t.Fatalf("RefreshTo(3) error = %v", err)
	}
	if _, ok := idx.Find(int64(9)); ok {
		t.Fatalf("Find(9) after detach = true, want false")
	}
}

func TestUniqueKeyListenForDeltaUpdates(t *testing.T) {
	retriever := newLifecycleFixtureRetriever(t)
	c, err := consumer.New(retriever)
	if err != nil {
		t.Fatalf("consumer.New() error = %v", err)
	}
	if err := c.RefreshTo(context.Background(), 1); err != nil {
		t.Fatalf("RefreshTo(1) error = %v", err)
	}
	idx, err := NewUniqueKey(c.Engine(), "Movie", "id")
	if err != nil {
		t.Fatalf("NewUniqueKey() error = %v", err)
	}
	if _, ok := idx.Find(int64(8)); ok {
		t.Fatalf("Find(8) before delta = true, want false")
	}
	if err := idx.ListenForDeltaUpdates(c); err != nil {
		t.Fatalf("ListenForDeltaUpdates() error = %v", err)
	}
	if err := c.RefreshTo(context.Background(), 2); err != nil {
		t.Fatalf("RefreshTo(2) error = %v", err)
	}
	if ordinal, ok := idx.Find(int64(8)); !ok || ordinal != 1 {
		t.Fatalf("Find(8) after delta = %d/%v, want 1/true", ordinal, ok)
	}
	idx.DetachFromDeltaUpdates()
	if err := c.RefreshTo(context.Background(), 3); err != nil {
		t.Fatalf("RefreshTo(3) error = %v", err)
	}
	if _, ok := idx.Find(int64(9)); ok {
		t.Fatalf("Find(9) after detach = true, want false")
	}
}

func TestHashIndexListenForDeltaUpdates(t *testing.T) {
	retriever := newLifecycleFixtureRetriever(t)
	c, err := consumer.New(retriever)
	if err != nil {
		t.Fatalf("consumer.New() error = %v", err)
	}
	if err := c.RefreshTo(context.Background(), 1); err != nil {
		t.Fatalf("RefreshTo(1) error = %v", err)
	}
	idx, err := NewHashIndex(c.Engine(), "Movie", "", "rating")
	if err != nil {
		t.Fatalf("NewHashIndex() error = %v", err)
	}
	if got := idx.FindOrdinals(int32(84)); len(got) != 0 {
		t.Fatalf("FindOrdinals(84) before delta = %v, want []", got)
	}
	if err := idx.ListenForDeltaUpdates(c); err != nil {
		t.Fatalf("ListenForDeltaUpdates() error = %v", err)
	}
	if err := c.RefreshTo(context.Background(), 2); err != nil {
		t.Fatalf("RefreshTo(2) error = %v", err)
	}
	if got := idx.FindOrdinals(int32(84)); len(got) != 1 || got[0] != 1 {
		t.Fatalf("FindOrdinals(84) after delta = %v, want [1]", got)
	}
	if err := idx.LifecycleError(); err != nil {
		t.Fatalf("LifecycleError() = %v, want nil", err)
	}
	idx.DetachFromDeltaUpdates()
	if err := c.RefreshTo(context.Background(), 3); err != nil {
		t.Fatalf("RefreshTo(3) error = %v", err)
	}
	if got := idx.FindOrdinals(int32(126)); len(got) != 0 {
		t.Fatalf("FindOrdinals(126) after detach = %v, want []", got)
	}
}

func newLifecycleFixtureRetriever(t *testing.T) *chainRetriever {
	t.Helper()
	movieSchema := mustLifecycleSchema(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "title", Type: schema.Reference, ReferencedType: "String"},
		{Name: "rating", Type: schema.Int},
	}, "id"))
	e := write.New()
	if err := e.AddType(movieSchema); err != nil {
		t.Fatalf("AddType() error = %v", err)
	}
	// Version v holds the first v movies.
	movies := []struct {
		id     int64
		title  string
		rating int32
	}{{7, "first", 42}, {8, "second", 84}, {9, "third", 126}}
	r := &chainRetriever{snapshots: map[int64][]byte{}, deltas: map[[2]int64][]byte{}}
	for v := int64(1); v <= 3; v++ {
		if v > 1 {
			e.PrepareForNextCycle()
		}
		for _, m := range movies[:v] {
			title, err := e.AddString(m.title)
			if err != nil {
				t.Fatalf("v%d AddString(%s) error = %v", v, m.title, err)
			}
			if _, err := e.Add("Movie", write.Record{"id": m.id, "title": write.Ref(title), "rating": m.rating}); err != nil {
				t.Fatalf("v%d Add(%d) error = %v", v, m.id, err)
			}
		}
		var snapshot bytes.Buffer
		if err := e.WriteSnapshot(&snapshot); err != nil {
			t.Fatalf("v%d WriteSnapshot() error = %v", v, err)
		}
		r.snapshots[v] = snapshot.Bytes()
		if v > 1 {
			var delta bytes.Buffer
			if err := e.WriteDelta(&delta); err != nil {
				t.Fatalf("v%d WriteDelta() error = %v", v, err)
			}
			r.deltas[[2]int64{v - 1, v}] = delta.Bytes()
		}
	}
	return r
}

func mustLifecycleSchema(s schema.Schema, err error) schema.Schema {
	if err != nil {
		panic(err)
	}
	return s
}
