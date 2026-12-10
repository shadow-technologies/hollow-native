// SPDX-License-Identifier: Apache-2.0

package diff

import (
	"bytes"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// Records are matched by primary key: movie 1 is removed and movie 2
// added, although both have ordinal 0.
func TestObjectsMatchesByPrimaryKey(t *testing.T) {
	movieSchema := must(schema.Object("Movie", []schema.Field{{Name: "id", Type: schema.Long}}, "id"))
	state := func(id int64) read.Engine {
		w := write.New()
		if err := w.AddType(movieSchema); err != nil {
			t.Fatal(err)
		}
		if _, err := w.Add("Movie", write.Record{"id": id}); err != nil {
			t.Fatal(err)
		}
		var buf bytes.Buffer
		if err := w.WriteSnapshot(&buf); err != nil {
			t.Fatal(err)
		}
		e, err := read.ReadSnapshot(&buf)
		if err != nil {
			t.Fatal(err)
		}
		return e
	}
	result := Objects(state(1), state(2))
	if len(result.TypeChanges) != 1 {
		t.Fatalf("diff result = %+v", result)
	}
	c := result.TypeChanges[0]
	if len(c.Modified) != 0 || len(c.Removed) != 1 || len(c.Added) != 1 {
		t.Fatalf("diff result = %+v", c)
	}
	if r := Objects(state(1), state(1)); len(r.TypeChanges) != 0 {
		t.Fatalf("equal states differ: %+v", r)
	}
}

func must(s schema.Schema, err error) schema.Schema {
	if err != nil {
		panic(err)
	}
	return s
}
