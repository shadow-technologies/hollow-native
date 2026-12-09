package consumer

import (
	"bytes"
	"context"
	"io"
	"os"
	"testing"
)

func TestCachedRetrieverStoresAndReusesSnapshot(t *testing.T) {
	next := &countingRetriever{snapshots: map[int64][]byte{1: []byte("snapshot")}}
	cache := CachedRetriever{Root: t.TempDir(), Next: next}
	first, err := cache.RetrieveSnapshot(context.Background(), 1)
	if err != nil {
		t.Fatalf("first RetrieveSnapshot() error = %v", err)
	}
	data, _ := io.ReadAll(first)
	_ = first.Close()
	if string(data) != "snapshot" || next.snapshotCalls != 1 {
		t.Fatalf("first data/calls = %q/%d", data, next.snapshotCalls)
	}
	second, err := cache.RetrieveSnapshot(context.Background(), 1)
	if err != nil {
		t.Fatalf("second RetrieveSnapshot() error = %v", err)
	}
	_, _ = io.ReadAll(second)
	_ = second.Close()
	if next.snapshotCalls != 1 {
		t.Fatalf("fallback calls = %d, want 1", next.snapshotCalls)
	}
}

type countingRetriever struct {
	snapshots     map[int64][]byte
	snapshotCalls int
}

func (r *countingRetriever) RetrieveSnapshot(_ context.Context, version int64) (io.ReadCloser, error) {
	r.snapshotCalls++
	return io.NopCloser(bytes.NewReader(r.snapshots[version])), nil
}

func (r *countingRetriever) RetrieveDelta(context.Context, int64, int64) (io.ReadCloser, error) {
	return nil, os.ErrNotExist
}
