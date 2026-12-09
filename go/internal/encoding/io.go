package encoding

import (
	"bufio"
	"io"
)

type byteReader interface {
	io.Reader
	io.ByteReader
}

func ensureByteReader(r io.Reader) byteReader {
	if br, ok := r.(io.ByteReader); ok {
		return struct {
			io.Reader
			io.ByteReader
		}{Reader: r, ByteReader: br}
	}
	return bufio.NewReader(r)
}

type byteWriter struct {
	w io.Writer
}

func (w byteWriter) WriteByte(b byte) error {
	_, err := w.w.Write([]byte{b})
	return err
}
