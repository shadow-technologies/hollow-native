package write

import (
	"bytes"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
)

type structMovie struct {
	ID     int64   `hollow:"id,key"`
	Title  string  `hollow:"title"`
	Rating int32   `hollow:"rating"`
	Active bool    `hollow:"active"`
	Score  float32 `hollow:"score"`
}

func TestAddStructWritesReadableRecord(t *testing.T) {
	engine := New()
	if _, err := AddStruct(engine, structMovie{ID: 1, Title: "Struct", Rating: 5, Active: true, Score: 1.25}); err != nil {
		t.Fatalf("AddStruct() error = %v", err)
	}
	var buf bytes.Buffer
	if err := engine.WriteSnapshot(&buf); err != nil {
		t.Fatalf("WriteSnapshot() error = %v", err)
	}
	readEngine, err := read.ReadSnapshot(bytes.NewReader(buf.Bytes()))
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	typ, ok := readEngine.Type("structMovie")
	if !ok {
		t.Fatalf("structMovie type missing")
	}
	title, ok := typ.Object.ReadString(0, "title")
	if !ok || title != "Struct" {
		t.Fatalf("title = %q/%v, want Struct/true", title, ok)
	}
	score, ok := typ.Object.ReadFloat(0, "score")
	if !ok || score != 1.25 {
		t.Fatalf("score = %v/%v, want 1.25/true", score, ok)
	}
}
