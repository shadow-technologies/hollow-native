// SPDX-License-Identifier: Apache-2.0

package blob

import (
	"bufio"
	"encoding/binary"
	"fmt"
	"io"

	hollowenc "github.com/shadow-technologies/hollow-native/go/internal/encoding"
	"github.com/shadow-technologies/hollow-native/go/internal/javadata"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// HeaderVersion is the format version every snapshot, delta and header blob
// starts with (Java's HollowBlobHeader.HOLLOW_BLOB_VERSION_HEADER). It is the
// only version ReadHeader accepts.
const HeaderVersion int32 = 1030

// Header is the header every Hollow blob starts with (Java's
// HollowBlobHeader): the randomized tags of the states the blob leads from
// and to, the data model, and the header tags of the state.
type Header struct {
	// BlobFormatVersion is the blob's format version, HeaderVersion.
	BlobFormatVersion int32
	// OriginRandomizedTag identifies the state a delta or reverse delta
	// applies to.
	OriginRandomizedTag int64
	// DestRandomizedTag identifies the state the blob holds or leads to.
	DestRandomizedTag int64
	// Schemas lists the data model's schemas, nil when the blob carries
	// none in its header.
	Schemas []schema.Schema
	// HeaderTags holds the state's header tags; never nil after ReadHeader.
	HeaderTags map[string]string
}

// Reader reads the parts of a blob in order: its header, then the number of
// type states that follow. The read package reads the type states.
type Reader struct {
	r byteReader
}

// NewReader returns a reader of the blob r holds. If r does not implement
// [io.ByteReader] it is read through a buffer, and the reader may consume
// bytes past what it returns.
func NewReader(r io.Reader) *Reader {
	return &Reader{r: ensureByteReader(r)}
}

// ReadHeader reads the header at the start of a blob, as
// NewReader(r).ReadHeader does.
func ReadHeader(r io.Reader) (Header, error) {
	return NewReader(r).ReadHeader()
}

// ReadHeader reads the blob's header. It returns an error for a blob of
// another format version, the reader's error (io.EOF or
// io.ErrUnexpectedEOF for a truncated header), and the error of
// schema.ReadBinary for a schema that does not decode.
func (r *Reader) ReadHeader() (Header, error) {
	version, err := r.readInt()
	if err != nil {
		return Header{}, err
	}
	if version != HeaderVersion {
		return Header{}, fmt.Errorf("unsupported hollow blob header version %d", version)
	}

	origin, err := r.readLong()
	if err != nil {
		return Header{}, err
	}
	dest, err := r.readLong()
	if err != nil {
		return Header{}, err
	}

	header := Header{
		BlobFormatVersion:   version,
		OriginRandomizedTag: origin,
		DestRandomizedTag:   dest,
		HeaderTags:          map[string]string{},
	}

	oldEnvelopeBytes, err := hollowenc.ReadVInt(r.r)
	if err != nil {
		return Header{}, err
	}
	if oldEnvelopeBytes != 0 {
		header.Schemas, err = r.readSchemas()
		if err != nil {
			return Header{}, err
		}
		if err := r.skipForwardCompatibilityBytes(); err != nil {
			return Header{}, err
		}
	}

	tags, err := r.readHeaderTags()
	if err != nil {
		return Header{}, err
	}
	header.HeaderTags = tags
	return header, nil
}

// ReadNumStates reads the number of type states that follow the header of
// a snapshot or delta blob. Call it after ReadHeader.
func (r *Reader) ReadNumStates() (int32, error) {
	return hollowenc.ReadVInt(r.r)
}

func (r *Reader) readSchemas() ([]schema.Schema, error) {
	count, err := hollowenc.ReadVInt(r.r)
	if err != nil {
		return nil, err
	}
	if count < 0 {
		return nil, fmt.Errorf("negative schema count %d", count)
	}
	schemas := make([]schema.Schema, 0, count)
	for i := int32(0); i < count; i++ {
		s, err := schema.ReadBinary(r.r)
		if err != nil {
			return nil, err
		}
		schemas = append(schemas, s)
	}
	return schemas, nil
}

func (r *Reader) skipForwardCompatibilityBytes() error {
	n, err := hollowenc.ReadVInt(r.r)
	if err != nil {
		return err
	}
	if n < 0 {
		return fmt.Errorf("negative forward-compatible byte count %d", n)
	}
	_, err = io.CopyN(io.Discard, r.r, int64(n))
	return err
}

func (r *Reader) readHeaderTags() (map[string]string, error) {
	count, err := r.readShort()
	if err != nil {
		return nil, err
	}
	tags := make(map[string]string, count)
	for i := 0; i < int(count); i++ {
		k, err := javadata.ReadUTF(r.r)
		if err != nil {
			return nil, err
		}
		v, err := javadata.ReadUTF(r.r)
		if err != nil {
			return nil, err
		}
		tags[k] = v
	}
	return tags, nil
}

func (r *Reader) readInt() (int32, error) {
	var buf [4]byte
	if _, err := io.ReadFull(r.r, buf[:]); err != nil {
		return 0, err
	}
	return int32(binary.BigEndian.Uint32(buf[:])), nil
}

func (r *Reader) readLong() (int64, error) {
	var buf [8]byte
	if _, err := io.ReadFull(r.r, buf[:]); err != nil {
		return 0, err
	}
	return int64(binary.BigEndian.Uint64(buf[:])), nil
}

func (r *Reader) readShort() (uint16, error) {
	var buf [2]byte
	if _, err := io.ReadFull(r.r, buf[:]); err != nil {
		return 0, err
	}
	return binary.BigEndian.Uint16(buf[:]), nil
}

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
