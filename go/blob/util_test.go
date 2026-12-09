package blob

import (
	"bytes"
	"io"
	"testing"
)

func TestCompressionHooksRoundTrip(t *testing.T) {
	var buf bytes.Buffer
	w, err := GzipCompression{}.Compress(&buf)
	if err != nil {
		t.Fatalf("Compress() error = %v", err)
	}
	if _, err := w.Write([]byte("hollow")); err != nil {
		t.Fatalf("Write() error = %v", err)
	}
	if err := w.Close(); err != nil {
		t.Fatalf("Close() error = %v", err)
	}
	r, err := GzipCompression{}.Decompress(&buf)
	if err != nil {
		t.Fatalf("Decompress() error = %v", err)
	}
	got, err := io.ReadAll(r)
	if err != nil {
		t.Fatalf("ReadAll() error = %v", err)
	}
	if string(got) != "hollow" {
		t.Fatalf("round trip = %q, want hollow", got)
	}
}

func TestLocalBlobNames(t *testing.T) {
	tests := map[Kind]string{
		Snapshot:     "snapshot-2",
		Delta:        "delta-1-2",
		ReverseDelta: "reversedelta-1-2",
	}
	for kind, want := range tests {
		if got := LocalName(kind, 1, 2); got != want {
			t.Fatalf("LocalName(%s) = %q, want %q", kind, got, want)
		}
	}
}

func TestChecksumBytesUsesJavaHash(t *testing.T) {
	if got := ChecksumBytes([]byte("Movie")); got != 1703479209 {
		t.Fatalf("ChecksumBytes() = %d, want Java fixture hash", got)
	}
}
