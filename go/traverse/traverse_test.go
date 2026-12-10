// SPDX-License-Identifier: Apache-2.0

package traverse

import (
	"bytes"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

func TestReferencesTraversesObjectAndString(t *testing.T) {
	writer := write.New()
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "title", Type: schema.Reference, ReferencedType: "String"},
	}, "id"))
	if err := writer.AddType(movieSchema); err != nil {
		t.Fatalf("AddType() error = %v", err)
	}
	title, err := writer.AddString("Traverse")
	if err != nil {
		t.Fatalf("AddString() error = %v", err)
	}
	if _, err := writer.Add("Movie", write.Record{"id": int64(1), "title": write.Ref(title)}); err != nil {
		t.Fatalf("Add() error = %v", err)
	}
	var buf bytes.Buffer
	if err := writer.WriteSnapshot(&buf); err != nil {
		t.Fatalf("WriteSnapshot() error = %v", err)
	}
	engine, err := read.ReadSnapshot(bytes.NewReader(buf.Bytes()))
	if err != nil {
		t.Fatalf("ReadSnapshot() error = %v", err)
	}
	var visited []string
	References(engine, "Movie", 0, func(typeName string, ordinal int32) bool {
		visited = append(visited, typeName)
		return true
	})
	if len(visited) != 2 || visited[0] != "Movie" || visited[1] != "String" {
		t.Fatalf("visited = %v, want [Movie String]", visited)
	}
}

func must(s schema.Schema, err error) schema.Schema {
	if err != nil {
		panic(err)
	}
	return s
}
