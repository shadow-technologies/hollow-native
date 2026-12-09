package encoding

import (
	"bytes"
	"fmt"
	"io"
)

func EncodeGaps(ordinals []int32) ([]byte, error) {
	var buf bytes.Buffer
	var previous int32
	for i, ordinal := range ordinals {
		gap := ordinal
		if i > 0 {
			gap = ordinal - previous
		}
		if gap < 0 {
			return nil, fmt.Errorf("ordinals must be sorted ascending")
		}
		if err := WriteVInt(&buf, gap); err != nil {
			return nil, err
		}
		previous = ordinal
	}
	return buf.Bytes(), nil
}

func DecodeGaps(data []byte) ([]int32, error) {
	r := bytes.NewReader(data)
	var out []int32
	var current int32
	for r.Len() > 0 {
		gap, err := ReadVInt(r)
		if err != nil {
			return nil, err
		}
		current += gap
		out = append(out, current)
	}
	return out, nil
}

func ReadGapEncoded(r io.Reader) ([]int32, error) {
	br := ensureByteReader(r)
	length, err := ReadVLong(br)
	if err != nil {
		return nil, err
	}
	if length < 0 {
		return nil, fmt.Errorf("negative gap-encoded byte length %d", length)
	}
	data := make([]byte, length)
	if _, err := io.ReadFull(br, data); err != nil {
		return nil, err
	}
	return DecodeGaps(data)
}

func WriteGapEncoded(w io.Writer, ordinals []int32) error {
	bw, ok := w.(io.ByteWriter)
	if !ok {
		bw = byteWriter{w: w}
	}
	data, err := EncodeGaps(ordinals)
	if err != nil {
		return err
	}
	if err := WriteVLong(bw, int64(len(data))); err != nil {
		return err
	}
	_, err = w.Write(data)
	return err
}
