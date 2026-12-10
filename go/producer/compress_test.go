// SPDX-License-Identifier: Apache-2.0

package producer

import (
	"bytes"
	"context"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/blob"
	"github.com/shadow-technologies/hollow-native/go/consumer"
)

// With a blob compressor the producer publishes compressed blobs (its
// integrity check reading them through the compressor), and a consumer
// configured with the same compressor follows the chain through the
// in-memory retriever; a restore reads them too.
func TestBlobCompressorAndInMemoryRetriever(t *testing.T) {
	ctx := context.Background()
	pub := NewInMemoryPublisher()
	gz := blob.GzipCompression{}
	p := newTestProducer(t, pub, WithBlobCompressor(gz))
	mustCycle(t, p, movies("a"))
	mustCycle(t, p, movies("a", "b"))
	mustCycle(t, p, movies("b", "c"))
	for _, name := range pub.Names() {
		data, _ := pub.get(name)
		if !bytes.HasPrefix(data, []byte{0x1f, 0x8b}) {
			t.Fatalf("%s is not gzip-compressed", name)
		}
	}
	c, err := consumer.New(pub.Retriever(), consumer.WithBlobCompressor(gz))
	if err != nil {
		t.Fatal(err)
	}
	for _, v := range []int64{1, 3, 2} {
		if err := c.RefreshTo(ctx, v); err != nil || c.Version() != v {
			t.Fatalf("RefreshTo(%d): %v, at %d", v, err, c.Version())
		}
	}
	engine := c.Engine()
	if got, want := logical(&engine), logical(readSnapshot(t, uncompressed(t, pub, "snapshot-2"))); got != want {
		t.Fatalf("version 2 through deltas:\n%s\nsnapshot:\n%s", got, want)
	}
	if _, err := consumer.New(pub.Retriever()); err != nil {
		t.Fatal(err)
	}
	plain, _ := consumer.New(pub.Retriever())
	if err := plain.RefreshTo(ctx, 1); err == nil {
		t.Fatal("a consumer without the compressor read a compressed snapshot")
	}

	restored := newTestProducer(t, pub, WithBlobCompressor(gz))
	if err := restored.Restore(ctx, 3, pub.Retriever()); err != nil {
		t.Fatal(err)
	}
}

func uncompressed(t *testing.T, pub *InMemoryPublisher, name string) []byte {
	t.Helper()
	data, ok := pub.get(name)
	if !ok {
		t.Fatalf("%s not published", name)
	}
	r, err := blob.GzipCompression{}.Decompress(bytes.NewReader(data))
	if err != nil {
		t.Fatal(err)
	}
	var out bytes.Buffer
	if _, err := out.ReadFrom(r); err != nil {
		t.Fatal(err)
	}
	return out.Bytes()
}
