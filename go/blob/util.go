// SPDX-License-Identifier: Apache-2.0

package blob

import (
	"compress/gzip"
	"fmt"
	"io"
	"path/filepath"
)

// Kind is the kind of a blob, named as in Hollow's filesystem layout.
type Kind string

// The kinds of blob a delta chain is made of.
const (
	Snapshot     Kind = "snapshot"
	Delta        Kind = "delta"
	ReverseDelta Kind = "reversedelta"
)

// Compressor compresses the blobs a producer publishes and decompresses
// them for a consumer: Java's HollowProducer.BlobCompressor. Configure the
// same one on both sides (producer.WithBlobCompressor,
// consumer.WithBlobCompressor).
type Compressor interface {
	// Compress returns a writer that writes compressed data to w; closing
	// it flushes the data without closing w.
	Compress(w io.Writer) (io.WriteCloser, error)
	// Decompress returns a reader of the data r holds compressed; closing
	// it does not close r.
	Decompress(r io.Reader) (io.ReadCloser, error)
}

// NoCompression stores blobs as they are (Java's
// BlobCompressor.NO_COMPRESSION).
type NoCompression struct{}

// Compress returns w unchanged.
func (NoCompression) Compress(w io.Writer) (io.WriteCloser, error) {
	return nopWriteCloser{Writer: w}, nil
}

// Decompress returns r unchanged.
func (NoCompression) Decompress(r io.Reader) (io.ReadCloser, error) {
	return io.NopCloser(r), nil
}

// GzipCompression compresses blobs with gzip.
type GzipCompression struct {
	// Level is the gzip compression level; 0 means gzip's default level.
	Level int
}

// Compress returns a gzip writer to w.
func (c GzipCompression) Compress(w io.Writer) (io.WriteCloser, error) {
	level := c.Level
	if level == 0 {
		level = gzip.DefaultCompression
	}
	return gzip.NewWriterLevel(w, level)
}

// Decompress returns a gzip reader of r.
func (GzipCompression) Decompress(r io.Reader) (io.ReadCloser, error) {
	return gzip.NewReader(r)
}

// LocalName returns a blob's name in Hollow's filesystem layout:
// snapshot-<to>, delta-<from>-<to> or reversedelta-<from>-<to>.
func LocalName(kind Kind, fromVersion, toVersion int64) string {
	switch kind {
	case Snapshot:
		return fmt.Sprintf("snapshot-%d", toVersion)
	case Delta:
		return fmt.Sprintf("delta-%d-%d", fromVersion, toVersion)
	case ReverseDelta:
		return fmt.Sprintf("reversedelta-%d-%d", fromVersion, toVersion)
	default:
		return fmt.Sprintf("%s-%d-%d", kind, fromVersion, toVersion)
	}
}

// LocalPath returns the path of a blob under root (see LocalName).
func LocalPath(root string, kind Kind, fromVersion, toVersion int64) string {
	return filepath.Join(root, LocalName(kind, fromVersion, toVersion))
}

type nopWriteCloser struct {
	io.Writer
}

func (nopWriteCloser) Close() error {
	return nil
}
