package encoding

import (
	"bytes"
	"encoding/hex"
	"testing"
)

func TestGapEncodingRoundTrip(t *testing.T) {
	ordinals := []int32{0, 3, 4, 130}
	data, err := EncodeGaps(ordinals)
	if err != nil {
		t.Fatalf("EncodeGaps() error = %v", err)
	}
	if got := hex.EncodeToString(data); got != "0003017e" {
		t.Fatalf("EncodeGaps() = %s", got)
	}
	got, err := DecodeGaps(data)
	if err != nil {
		t.Fatalf("DecodeGaps() error = %v", err)
	}
	for i := range ordinals {
		if got[i] != ordinals[i] {
			t.Fatalf("DecodeGaps()[%d] = %d, want %d", i, got[i], ordinals[i])
		}
	}
}

func TestGapEncodedWireFormatIncludesByteLength(t *testing.T) {
	var buf bytes.Buffer
	if err := WriteGapEncoded(&buf, []int32{2, 5}); err != nil {
		t.Fatalf("WriteGapEncoded() error = %v", err)
	}
	if got := hex.EncodeToString(buf.Bytes()); got != "020203" {
		t.Fatalf("WriteGapEncoded() = %s, want 020203", got)
	}
	got, err := ReadGapEncoded(bytes.NewReader(buf.Bytes()))
	if err != nil {
		t.Fatalf("ReadGapEncoded() error = %v", err)
	}
	if len(got) != 2 || got[0] != 2 || got[1] != 5 {
		t.Fatalf("ReadGapEncoded() = %v, want [2 5]", got)
	}
}
