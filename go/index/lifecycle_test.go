package index

import (
	"bytes"
	"context"
	"fmt"
	"io"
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

type lifecycleFixtureRetriever struct {
	snapshots map[int64][]byte
	deltas    map[[2]int64][]byte
}

func (r *lifecycleFixtureRetriever) RetrieveSnapshot(_ context.Context, version int64) (io.ReadCloser, error) {
	data, ok := r.snapshots[version]
	if !ok {
		return nil, fmt.Errorf("snapshot %d not found", version)
	}
	return io.NopCloser(bytes.NewReader(data)), nil
}

func (r *lifecycleFixtureRetriever) RetrieveDelta(_ context.Context, fromVersion, toVersion int64) (io.ReadCloser, error) {
	data, ok := r.deltas[[2]int64{fromVersion, toVersion}]
	if !ok {
		return nil, fmt.Errorf("delta %d->%d not found", fromVersion, toVersion)
	}
	return io.NopCloser(bytes.NewReader(data)), nil
}

func newLifecycleFixtureRetriever(t *testing.T) *lifecycleFixtureRetriever {
	t.Helper()
	movieSchema := mustLifecycleSchema(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "title", Type: schema.Reference, ReferencedType: "String"},
		{Name: "rating", Type: schema.Int},
	}, "id"))
	v1 := write.New()
	if err := v1.AddType(movieSchema); err != nil {
		t.Fatalf("v1 AddType() error = %v", err)
	}
	v1Title0, err := v1.AddString("first")
	if err != nil {
		t.Fatalf("v1 AddString() error = %v", err)
	}
	if _, err := v1.Add("Movie", write.Record{"id": int64(7), "title": write.Ref(v1Title0), "rating": int32(42)}); err != nil {
		t.Fatalf("v1 Add() error = %v", err)
	}
	v2 := write.New()
	if err := v2.AddType(movieSchema); err != nil {
		t.Fatalf("v2 AddType() error = %v", err)
	}
	v2Title0, err := v2.AddString("first")
	if err != nil {
		t.Fatalf("v2 AddString(first) error = %v", err)
	}
	v2Title1, err := v2.AddString("second")
	if err != nil {
		t.Fatalf("v2 AddString(second) error = %v", err)
	}
	if _, err := v2.Add("Movie", write.Record{"id": int64(7), "title": write.Ref(v2Title0), "rating": int32(42)}); err != nil {
		t.Fatalf("v2 Add(first) error = %v", err)
	}
	if _, err := v2.Add("Movie", write.Record{"id": int64(8), "title": write.Ref(v2Title1), "rating": int32(84)}); err != nil {
		t.Fatalf("v2 Add(second) error = %v", err)
	}
	v3 := write.New()
	if err := v3.AddType(movieSchema); err != nil {
		t.Fatalf("v3 AddType() error = %v", err)
	}
	v3Title0, err := v3.AddString("first")
	if err != nil {
		t.Fatalf("v3 AddString(first) error = %v", err)
	}
	v3Title1, err := v3.AddString("second")
	if err != nil {
		t.Fatalf("v3 AddString(second) error = %v", err)
	}
	v3Title2, err := v3.AddString("third")
	if err != nil {
		t.Fatalf("v3 AddString(third) error = %v", err)
	}
	if _, err := v3.Add("Movie", write.Record{"id": int64(7), "title": write.Ref(v3Title0), "rating": int32(42)}); err != nil {
		t.Fatalf("v3 Add(first) error = %v", err)
	}
	if _, err := v3.Add("Movie", write.Record{"id": int64(8), "title": write.Ref(v3Title1), "rating": int32(84)}); err != nil {
		t.Fatalf("v3 Add(second) error = %v", err)
	}
	if _, err := v3.Add("Movie", write.Record{"id": int64(9), "title": write.Ref(v3Title2), "rating": int32(126)}); err != nil {
		t.Fatalf("v3 Add(third) error = %v", err)
	}
	var (
		snapshot1 bytes.Buffer
		snapshot2 bytes.Buffer
		snapshot3 bytes.Buffer
		delta12   bytes.Buffer
		delta23   bytes.Buffer
	)
	if err := v1.WriteSnapshot(&snapshot1); err != nil {
		t.Fatalf("v1 WriteSnapshot() error = %v", err)
	}
	if err := v2.WriteSnapshot(&snapshot2); err != nil {
		t.Fatalf("v2 WriteSnapshot() error = %v", err)
	}
	if err := v3.WriteSnapshot(&snapshot3); err != nil {
		t.Fatalf("v3 WriteSnapshot() error = %v", err)
	}
	if err := v2.WriteDeltaFrom(v1, &delta12); err != nil {
		t.Fatalf("v2 WriteDeltaFrom(v1) error = %v", err)
	}
	if err := v3.WriteDeltaFrom(v2, &delta23); err != nil {
		t.Fatalf("v3 WriteDeltaFrom(v2) error = %v", err)
	}
	return &lifecycleFixtureRetriever{
		snapshots: map[int64][]byte{
			1: snapshot1.Bytes(),
			2: snapshot2.Bytes(),
			3: snapshot3.Bytes(),
		},
		deltas: map[[2]int64][]byte{
			{1, 2}: delta12.Bytes(),
			{2, 3}: delta23.Bytes(),
		},
	}
}

func mustLifecycleSchema(s schema.Schema, err error) schema.Schema {
	if err != nil {
		panic(err)
	}
	return s
}
