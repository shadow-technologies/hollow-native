package consumer

import (
	"context"
	"fmt"
	"io"
	"os"
	"path/filepath"
)

type CachedRetriever struct {
	Root string
	Next BlobRetriever
}

func (r CachedRetriever) RetrieveSnapshot(ctx context.Context, version int64) (io.ReadCloser, error) {
	return r.retrieve(ctx, fmt.Sprintf("snapshot-%d.bin", version), func() (io.ReadCloser, error) {
		return r.Next.RetrieveSnapshot(ctx, version)
	})
}

func (r CachedRetriever) RetrieveDelta(ctx context.Context, fromVersion, toVersion int64) (io.ReadCloser, error) {
	return r.retrieve(ctx, fmt.Sprintf("delta-%d-%d.bin", fromVersion, toVersion), func() (io.ReadCloser, error) {
		return r.Next.RetrieveDelta(ctx, fromVersion, toVersion)
	})
}

func (r CachedRetriever) retrieve(ctx context.Context, name string, fetch func() (io.ReadCloser, error)) (io.ReadCloser, error) {
	path := filepath.Join(r.Root, name)
	if f, err := openContext(ctx, path); err == nil {
		return f, nil
	}
	if r.Next == nil {
		return nil, fmt.Errorf("cached blob %s missing and no fallback retriever configured", name)
	}
	rc, err := fetch()
	if err != nil {
		return nil, err
	}
	defer rc.Close()
	if err := os.MkdirAll(r.Root, 0o755); err != nil {
		return nil, err
	}
	tmp := path + ".tmp"
	f, err := os.Create(tmp)
	if err != nil {
		return nil, err
	}
	if _, err := io.Copy(f, rc); err != nil {
		_ = f.Close()
		return nil, err
	}
	if err := f.Close(); err != nil {
		return nil, err
	}
	if err := os.Rename(tmp, path); err != nil {
		return nil, err
	}
	return openContext(ctx, path)
}
