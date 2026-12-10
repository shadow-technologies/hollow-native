// SPDX-License-Identifier: Apache-2.0

package read_test

import (
	"bytes"
	"fmt"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// typedReadBenchState returns an object state of n records with an INT, a
// LONG and a STRING field, for the typed-read benchmarks.
func typedReadBenchState(b *testing.B, n int) *read.ObjectState {
	b.Helper()
	s, err := schema.Object("Rec", []schema.Field{
		{Name: "i", Type: schema.Int},
		{Name: "l", Type: schema.Long},
		{Name: "s", Type: schema.String},
	})
	if err != nil {
		b.Fatal(err)
	}
	w := write.New()
	if err := w.AddType(s); err != nil {
		b.Fatal(err)
	}
	for k := range n {
		if _, err := w.Add("Rec", write.Record{"i": int32(k), "l": int64(k) << 20, "s": "value"}); err != nil {
			b.Fatal(err)
		}
	}
	var blob bytes.Buffer
	if err := w.WriteSnapshot(&blob); err != nil {
		b.Fatal(err)
	}
	e, err := read.ReadSnapshot(&blob)
	if err != nil {
		b.Fatal(err)
	}
	t, _ := e.Type("Rec")
	return t.Object
}

const typedReadBenchRecords = 4096

// BenchmarkReadByName reads an INT and a LONG field by name: the path that
// checks the field's type.
func BenchmarkReadByName(b *testing.B) {
	o := typedReadBenchState(b, typedReadBenchRecords)
	var sum int64
	for k := 0; k < b.N; k++ {
		ordinal := int32(k % typedReadBenchRecords)
		i, _ := o.ReadInt(ordinal, "i")
		l, _ := o.ReadLong(ordinal, "l")
		sum += int64(i) + l
	}
	sink = sum
}

// BenchmarkReadByNameWide reads an INT and a LONG field by name from a
// type of 40 fields with names of the same length, near its end.
func BenchmarkReadByNameWide(b *testing.B) {
	fields := make([]schema.Field, 40)
	rec := write.Record{}
	for i := range fields {
		fields[i] = schema.Field{Name: fmt.Sprintf("attribute%02d", i), Type: schema.Int}
		if i%2 == 1 {
			fields[i].Type = schema.Long
		}
	}
	s, err := schema.Object("Wide", fields)
	if err != nil {
		b.Fatal(err)
	}
	w := write.New()
	if err := w.AddType(s); err != nil {
		b.Fatal(err)
	}
	for k := range typedReadBenchRecords {
		for i, f := range fields {
			if f.Type == schema.Int {
				rec[f.Name] = int32(k + i)
			} else {
				rec[f.Name] = int64(k+i) << 20
			}
		}
		if _, err := w.Add("Wide", rec); err != nil {
			b.Fatal(err)
		}
	}
	var blob bytes.Buffer
	if err := w.WriteSnapshot(&blob); err != nil {
		b.Fatal(err)
	}
	e, err := read.ReadSnapshot(&blob)
	if err != nil {
		b.Fatal(err)
	}
	t, _ := e.Type("Wide")
	o := t.Object
	b.ResetTimer()
	var sum int64
	for k := 0; k < b.N; k++ {
		ordinal := int32(k % typedReadBenchRecords)
		i, _ := o.ReadInt(ordinal, "attribute30")
		l, _ := o.ReadLong(ordinal, "attribute37")
		sum += int64(i) + l
	}
	sink = sum
}

// BenchmarkReadByIndex reads the same fields by index: the hot path
// generated APIs use, which does not check the field's type.
func BenchmarkReadByIndex(b *testing.B) {
	o := typedReadBenchState(b, typedReadBenchRecords)
	fi, fl := o.FieldIndex("i"), o.FieldIndex("l")
	var sum int64
	for k := 0; k < b.N; k++ {
		ordinal := int32(k % typedReadBenchRecords)
		i, _ := o.ReadIntByIndex(ordinal, fi)
		l, _ := o.ReadLongByIndex(ordinal, fl)
		sum += int64(i) + l
	}
	sink = sum
}

var sink int64
