// SPDX-License-Identifier: Apache-2.0

package codegen_test

import (
	"strings"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/codegen"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// A name with a non-printable character, which could end a comment of the
// generated file and inject code, is refused wherever it appears in a schema.
func TestGenerateRefusesNonPrintableNames(t *testing.T) {
	const bad = "Movie\n}\nfunc init() { panic(1) }\n//"
	movie := func() schema.Schema {
		return schema.Schema{Kind: schema.ObjectKind, Name: "Movie", Fields: []schema.Field{
			{Name: "id", Type: schema.Long},
			{Name: "next", Type: schema.Reference, ReferencedType: "Movie"},
		}}
	}
	cases := map[string]func() []schema.Schema{
		"type name": func() []schema.Schema {
			s := movie()
			s.Name, s.Fields[1].ReferencedType = bad, bad
			return []schema.Schema{s}
		},
		"field name": func() []schema.Schema {
			s := movie()
			s.Fields[0].Name = "id\r\nx"
			return []schema.Schema{s}
		},
		"primary key": func() []schema.Schema {
			s := movie()
			s.Fields[0].Name = "id "
			s.PrimaryKey = []string{"id "}
			return []schema.Schema{s}
		},
	}
	for name, schemas := range cases {
		if _, err := codegen.Generate(schemas(), codegen.Config{Package: "p"}); err == nil || !strings.Contains(err.Error(), "non-printable") {
			t.Errorf("%s: Generate err = %v, want a non-printable name error", name, err)
		}
		if _, err := codegen.NamesOf(schemas(), codegen.Config{Package: "p"}); err == nil {
			t.Errorf("%s: NamesOf accepted the schema", name)
		}
	}
	if _, err := codegen.Generate([]schema.Schema{movie()}, codegen.Config{Package: "p"}); err != nil {
		t.Fatalf("a valid schema: %v", err)
	}
}
