package blob

import (
	"compress/gzip"
	"fmt"
	"io"
	"path/filepath"

	hollowenc "github.com/shadow-technologies/hollow-native/go/internal/encoding"
)

type Kind string

const (
	Snapshot     Kind = "snapshot"
	Delta        Kind = "delta"
	ReverseDelta Kind = "reversedelta"
)

type Compressor interface {
	Compress(io.Writer) (io.WriteCloser, error)
	Decompress(io.Reader) (io.ReadCloser, error)
}

type NoCompression struct{}

func (NoCompression) Compress(w io.Writer) (io.WriteCloser, error) {
	return nopWriteCloser{Writer: w}, nil
}

func (NoCompression) Decompress(r io.Reader) (io.ReadCloser, error) {
	return io.NopCloser(r), nil
}

type GzipCompression struct {
	Level int
}

func (c GzipCompression) Compress(w io.Writer) (io.WriteCloser, error) {
	level := c.Level
	if level == 0 {
		level = gzip.DefaultCompression
	}
	return gzip.NewWriterLevel(w, level)
}

func (GzipCompression) Decompress(r io.Reader) (io.ReadCloser, error) {
	return gzip.NewReader(r)
}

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

func LocalPath(root string, kind Kind, fromVersion, toVersion int64) string {
	return filepath.Join(root, LocalName(kind, fromVersion, toVersion))
}

func ChecksumBytes(data []byte) int32 {
	return hollowenc.HashBytes(data)
}

type nopWriteCloser struct {
	io.Writer
}

func (nopWriteCloser) Close() error {
	return nil
}
