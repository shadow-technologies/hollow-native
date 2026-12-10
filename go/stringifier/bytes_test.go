// SPDX-License-Identifier: Apache-2.0

package stringifier

import (
	"bytes"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// BYTES values render as Java's stringifiers render them, with
// Arrays.toString(byte[]): the signed byte values.
func TestBytesFields(t *testing.T) {
	s, err := schema.Object("Blob", []schema.Field{{Name: "id", Type: schema.Int}, {Name: "data", Type: schema.Bytes}})
	if err != nil {
		t.Fatal(err)
	}
	w := write.New()
	if err := w.AddType(s); err != nil {
		t.Fatal(err)
	}
	for _, r := range []write.Record{
		{"id": int32(0), "data": []byte{1, 2, 0xfd, 0x7f, 0x80}},
		{"id": int32(1), "data": []byte{}},
		{"id": int32(2)},
	} {
		if _, err := w.Add("Blob", r); err != nil {
			t.Fatal(err)
		}
	}
	var blob bytes.Buffer
	if err := w.WriteSnapshot(&blob); err != nil {
		t.Fatal(err)
	}
	engine, err := read.ReadSnapshot(&blob)
	if err != nil {
		t.Fatal(err)
	}
	for ordinal, want := range []struct{ text, json string }{
		{`Blob(0){id:0, data:[1, 2, -3, 127, -128]}`, `{"_ordinal":0,"_type":"Blob","data":[1,2,-3,127,-128],"id":0}`},
		{`Blob(1){id:1, data:[]}`, `{"_ordinal":1,"_type":"Blob","data":[],"id":1}`},
		{`Blob(2){id:2, data:null}`, `{"_ordinal":2,"_type":"Blob","data":null,"id":2}`},
	} {
		text, err := Object(engine, "Blob", int32(ordinal))
		if err != nil || text != want.text {
			t.Errorf("Object(%d) = %q, %v; want %q", ordinal, text, err, want.text)
		}
		js, err := ObjectJSON(engine, "Blob", int32(ordinal))
		if err != nil || js != want.json {
			t.Errorf("ObjectJSON(%d) = %s, %v; want %s", ordinal, js, err, want.json)
		}
	}
}
