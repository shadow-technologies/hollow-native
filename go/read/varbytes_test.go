// SPDX-License-Identifier: Apache-2.0

package read_test

import (
	"bytes"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

func TestVarBytesReturnsStoredBytesWithoutCopying(t *testing.T) {
	s := must(schema.Object("Rec", []schema.Field{
		{Name: "id", Type: schema.Int},
		{Name: "name", Type: schema.String},
		{Name: "blob", Type: schema.Bytes},
	}))
	w := write.New()
	if err := w.AddType(s); err != nil {
		t.Fatal(err)
	}
	records := []write.Record{
		{"id": int32(0), "name": "plain", "blob": []byte{1, 2, 3}},
		{"id": int32(1), "name": "hé\U0001F600", "blob": []byte{}},
		{"id": int32(2)},
	}
	for _, r := range records {
		if _, err := w.Add("Rec", r); err != nil {
			t.Fatal(err)
		}
	}
	var buf bytes.Buffer
	if err := w.WriteSnapshot(&buf); err != nil {
		t.Fatal(err)
	}
	engine, err := read.ReadSnapshot(bytes.NewReader(buf.Bytes()))
	if err != nil {
		t.Fatal(err)
	}
	typ, _ := engine.Type("Rec")
	obj := typ.Object
	idField, nameField, blobField := obj.FieldIndex("id"), obj.FieldIndex("name"), obj.FieldIndex("blob")

	byID := map[int32]int32{}
	for o := range obj.Ordinals() {
		id, _ := obj.ReadIntByIndex(o, idField)
		byID[id] = o
	}

	// ASCII text is stored as itself.
	got, ok := obj.VarBytes(byID[0], nameField)
	if !ok || string(got) != "plain" {
		t.Fatalf("VarBytes(plain) = %q/%v", got, ok)
	}
	if cap(got) != len(got) {
		t.Fatalf("cap = %d, want %d", cap(got), len(got))
	}
	if got, ok := obj.VarBytes(byID[0], blobField); !ok || !bytes.Equal(got, []byte{1, 2, 3}) {
		t.Fatalf("VarBytes(blob) = %v/%v", got, ok)
	}

	// Non-ASCII text is one VarInt per UTF-16 code unit.
	got, ok = obj.VarBytes(byID[1], nameField)
	want := []byte{'h', 0x81, 0x69, 0x83, 0xB0, 0x3D, 0x83, 0xBC, 0x00}
	if !ok || !bytes.Equal(got, want) {
		t.Fatalf("VarBytes(non-ASCII) = % x/%v, want % x", got, ok, want)
	}
	if got, ok := obj.VarBytes(byID[1], blobField); !ok || len(got) != 0 {
		t.Fatalf("VarBytes(empty blob) = %v/%v, want empty/true", got, ok)
	}

	// Null values, fixed-length fields, bad field indexes and ordinals.
	if _, ok := obj.VarBytes(byID[2], nameField); ok {
		t.Fatalf("VarBytes(null string) ok = true")
	}
	if _, ok := obj.VarBytes(byID[2], blobField); ok {
		t.Fatalf("VarBytes(null bytes) ok = true")
	}
	if _, ok := obj.VarBytes(byID[0], idField); ok {
		t.Fatalf("VarBytes(int field) ok = true")
	}
	for _, f := range []int{-1, 3} {
		if _, ok := obj.VarBytes(byID[0], f); ok {
			t.Fatalf("VarBytes(field %d) ok = true", f)
		}
	}
	for _, o := range []int32{-1, obj.MaxOrdinal + 1} {
		if _, ok := obj.VarBytes(o, nameField); ok {
			t.Fatalf("VarBytes(ordinal %d) ok = true", o)
		}
	}

	if n := testing.AllocsPerRun(100, func() { obj.VarBytes(byID[1], nameField) }); n != 0 {
		t.Fatalf("VarBytes allocates %v times", n)
	}
}
