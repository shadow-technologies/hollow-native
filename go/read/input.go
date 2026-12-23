// SPDX-License-Identifier: Apache-2.0

package read

import (
	"bufio"
	"encoding/binary"
	"errors"
	"fmt"
	"io"
	"math"

	hollowenc "github.com/shadow-technologies/hollow-native/go/internal/encoding"
)

// ErrCorrupt is wrapped by every error that reports a structurally invalid
// blob (as opposed to an I/O failure or a truncated stream, which wrap
// io.ErrUnexpectedEOF).
var ErrCorrupt = errors.New("corrupt hollow blob")

func corruptf(format string, args ...any) error {
	return fmt.Errorf("%w: "+format, append([]any{ErrCorrupt}, args...)...)
}

// eagerAllocLimit bounds how much memory is allocated up front for a section
// whose length comes from the blob. Larger sections grow as data actually
// arrives, so a corrupt length cannot exhaust memory before the stream ends.
const eagerAllocLimit = 64 << 20

type byteReader interface {
	io.Reader
	io.ByteReader
}

func ensureByteReader(r io.Reader) byteReader {
	if br, ok := r.(byteReader); ok {
		return br
	}
	return bufio.NewReaderSize(r, 1<<16)
}

// input decodes the primitives of the Hollow blob format.
type input struct {
	r byteReader
}

func newInput(r io.Reader) *input { return &input{r: ensureByteReader(r)} }

// unexpectedEOF turns a clean EOF inside a structure into ErrUnexpectedEOF.
func unexpectedEOF(err error) error {
	if errors.Is(err, io.EOF) {
		return io.ErrUnexpectedEOF
	}
	return err
}

func (in *input) vint() (int32, error) {
	v, err := hollowenc.ReadVInt(in.r)
	return v, unexpectedEOF(err)
}

func (in *input) vlong() (int64, error) {
	v, err := hollowenc.ReadVLong(in.r)
	return v, unexpectedEOF(err)
}

// count reads a variable-length int that must not be negative.
func (in *input) count(what string) (int32, error) {
	v, err := in.vint()
	if err != nil {
		return 0, fmt.Errorf("read %s: %w", what, err)
	}
	if v < 0 {
		return 0, corruptf("negative %s %d", what, v)
	}
	return v, nil
}

// length reads a variable-length long that must not be negative.
func (in *input) length(what string) (int64, error) {
	v, err := in.vlong()
	if err != nil {
		return 0, fmt.Errorf("read %s: %w", what, err)
	}
	if v < 0 {
		return 0, corruptf("negative %s %d", what, v)
	}
	return v, nil
}

// maxOrdinal reads a max ordinal, which is -1 for an empty state.
func (in *input) maxOrdinal() (int32, error) {
	v, err := in.vint()
	if err != nil {
		return 0, fmt.Errorf("read max ordinal: %w", err)
	}
	// Delta builders use the exclusive end (max ordinal + 1) as an int32.
	if v < -1 || v == math.MaxInt32 {
		return 0, corruptf("max ordinal %d", v)
	}
	return v, nil
}

// bitWidth reads a field or element width in bits, at most limit.
func (in *input) bitWidth(what string, limit int32) (uint64, error) {
	v, err := in.vint()
	if err != nil {
		return 0, fmt.Errorf("read %s: %w", what, err)
	}
	if v < 0 || v > limit {
		return 0, corruptf("%s %d out of range [0, %d]", what, v, limit)
	}
	return uint64(v), nil
}

func (in *input) skip(n int64) error {
	if n == 0 {
		return nil
	}
	copied, err := io.CopyN(io.Discard, in.r, n)
	if copied < n && err == nil {
		err = io.ErrUnexpectedEOF
	}
	return unexpectedEOF(err)
}

// readFull reads n bytes, allocating no more than the stream provides.
func (in *input) readFull(n int64) ([]byte, error) {
	if n <= eagerAllocLimit {
		buf := make([]byte, n)
		_, err := io.ReadFull(in.r, buf)
		return buf, unexpectedEOF(err)
	}
	buf := make([]byte, 0, eagerAllocLimit)
	for int64(len(buf)) < n {
		chunk := min(n-int64(len(buf)), int64(max(len(buf), eagerAllocLimit)))
		start := len(buf)
		buf = append(buf, make([]byte, chunk)...)
		if _, err := io.ReadFull(in.r, buf[start:]); err != nil {
			return nil, unexpectedEOF(err)
		}
	}
	return buf, nil
}

// varData reads a length-prefixed byte section.
func (in *input) varData() ([]byte, error) {
	n, err := in.length("variable-length data size")
	if err != nil {
		return nil, err
	}
	data, err := in.readFull(n)
	if err != nil {
		return nil, fmt.Errorf("read variable-length data: %w", err)
	}
	return data, nil
}

func (in *input) skipVarData() error {
	n, err := in.length("variable-length data size")
	if err != nil {
		return err
	}
	return in.skip(n)
}

// packed reads a fixed-length data section: a long count, then big-endian
// words.
func (in *input) packed() (PackedArray, error) {
	n, err := in.length("fixed-length word count")
	if err != nil {
		return PackedArray{}, err
	}
	if n > (1<<63-1)/64-packedPadding {
		return PackedArray{}, corruptf("fixed-length word count %d", n)
	}
	var words []uint64
	if n*8 <= eagerAllocLimit {
		words = make([]uint64, n+packedPadding)
		if err := in.readWords(words[:n]); err != nil {
			return PackedArray{}, err
		}
	} else {
		words = make([]uint64, 0, eagerAllocLimit/8)
		for int64(len(words)) < n {
			chunk := min(n-int64(len(words)), int64(max(len(words), eagerAllocLimit/8)))
			start := len(words)
			words = append(words, make([]uint64, chunk)...)
			if err := in.readWords(words[start:]); err != nil {
				return PackedArray{}, err
			}
		}
		words = append(words, make([]uint64, packedPadding)...)
	}
	return PackedArray{words: words}, nil
}

// readWords fills words with big-endian words from the stream, reading them
// straight into place.
func (in *input) readWords(words []uint64) error {
	raw := wordBytes(words)
	if _, err := io.ReadFull(in.r, raw); err != nil {
		return fmt.Errorf("read fixed-length data: %w", unexpectedEOF(err))
	}
	for i := range words {
		words[i] = binary.BigEndian.Uint64(raw[i*8:])
	}
	return nil
}

func (in *input) skipPacked() error {
	n, err := in.length("fixed-length word count")
	if err != nil {
		return err
	}
	if n > (1<<63-1)/8 {
		return corruptf("fixed-length word count %d", n)
	}
	return in.skip(n * 8)
}

// ordinals reads a gap-encoded, strictly ascending ordinal list.
func (in *input) ordinals() ([]int32, error) {
	n, err := in.length("ordinal list size")
	if err != nil {
		return nil, err
	}
	data, err := in.readFull(n)
	if err != nil {
		return nil, fmt.Errorf("read ordinal list: %w", err)
	}
	// Every ordinal ends with a byte whose high bit is clear.
	count := 0
	for _, b := range data {
		count += int(^b >> 7)
	}
	out := make([]int32, 0, count)
	var current int64
	for i := 0; i < len(data); {
		var gap uint32
		for j := 0; ; j++ {
			if i >= len(data) || j == 5 {
				return nil, corruptf("malformed ordinal list")
			}
			b := data[i]
			i++
			gap = gap<<7 | uint32(b&0x7f)
			if b&0x80 == 0 {
				break
			}
		}
		if len(out) > 0 && gap == 0 {
			return nil, corruptf("duplicate ordinal %d in ordinal list", current)
		}
		current += int64(gap)
		if current > 1<<31-1 {
			return nil, corruptf("ordinal %d out of range", current)
		}
		out = append(out, int32(current))
	}
	return out, nil
}

func (in *input) skipOrdinals() error {
	n, err := in.length("ordinal list size")
	if err != nil {
		return err
	}
	return in.skip(n)
}

// populated reads a serialized populated-ordinals bit set: a 4-byte word
// count, then big-endian words.
func (in *input) populated() ([]uint64, error) {
	var buf [4]byte
	if _, err := io.ReadFull(in.r, buf[:]); err != nil {
		return nil, fmt.Errorf("read populated ordinals: %w", unexpectedEOF(err))
	}
	n := int64(binary.BigEndian.Uint32(buf[:]))
	if n*8 <= eagerAllocLimit {
		words := make([]uint64, n)
		return words, in.readWords(words)
	}
	words := make([]uint64, 0, eagerAllocLimit/8)
	for int64(len(words)) < n {
		chunk := min(n-int64(len(words)), int64(max(len(words), eagerAllocLimit/8)))
		start := len(words)
		words = append(words, make([]uint64, chunk)...)
		if err := in.readWords(words[start:]); err != nil {
			return nil, err
		}
	}
	return words, nil
}

// numShards reads the shard count that precedes every type's payload.
func (in *input) numShards() (int32, error) {
	backCompat, err := in.vint()
	if err != nil {
		return 0, fmt.Errorf("read shard header: %w", err)
	}
	if backCompat == 0 {
		return 1, nil // written before sharding existed: always one shard
	}
	skip, err := in.count("forward-compatibility byte count")
	if err != nil {
		return 0, err
	}
	if err := in.skip(int64(skip)); err != nil {
		return 0, fmt.Errorf("skip forward-compatibility bytes: %w", err)
	}
	n, err := in.vint()
	if err != nil {
		return 0, fmt.Errorf("read shard count: %w", err)
	}
	if n <= 0 || n&(n-1) != 0 {
		return 0, corruptf("shard count %d is not a power of two", n)
	}
	return n, nil
}
