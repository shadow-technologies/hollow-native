package encoding

import (
	"bytes"
	"encoding/hex"
	"testing"
)

func TestFixedLengthArraySetGetAcrossWordBoundary(t *testing.T) {
	arr := NewFixedLengthArray(128)
	arr.Set(60, 12, 0xabc)
	if got := arr.Get(60, 12); got != 0xabc {
		t.Fatalf("Get() = %#x, want 0xabc", got)
	}
}

func TestFixedLengthArrayWireFormat(t *testing.T) {
	arr := NewFixedLengthArray(65)
	arr.Set(0, 8, 0xaa)
	arr.Set(64, 1, 1)

	var buf bytes.Buffer
	if err := arr.Write(&buf); err != nil {
		t.Fatalf("Write() error = %v", err)
	}
	if got := hex.EncodeToString(buf.Bytes()); got != "0200000000000000aa0000000000000001" {
		t.Fatalf("Write() = %s", got)
	}

	read, err := ReadFixedLengthArray(bytes.NewReader(buf.Bytes()))
	if err != nil {
		t.Fatalf("ReadFixedLengthArray() error = %v", err)
	}
	if read.Get(0, 8) != 0xaa || read.Get(64, 1) != 1 {
		t.Fatalf("ReadFixedLengthArray() did not preserve values")
	}
}
