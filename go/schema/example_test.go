// SPDX-License-Identifier: Apache-2.0

package schema_test

import (
	"bytes"
	"fmt"

	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// A data model in Hollow's schema language, parsed and rendered back.
func Example() {
	schemas, err := schema.ParseAll(`
		Movie @PrimaryKey(id) {
			long id;
			string title;      // stored in the record
			String director;   // a reference to the type String
			CastList cast;
		}
		String { string value; }
		Actor @PrimaryKey(actorId) { long actorId; string name; }
		CastList List<Actor>;
		ActorSet Set<Actor> @HashKey(actorId);
	`)
	if err != nil {
		panic(err)
	}
	for _, s := range schemas {
		fmt.Printf("%-8s %-6s %s\n", s.Name, s.Kind, s.PrimaryKey)
	}
	fmt.Println(schemas[0])
	fmt.Println(schemas[4])
	// Output:
	// Movie    object [id]
	// String   object []
	// Actor    object [actorId]
	// CastList list   []
	// ActorSet set    []
	// Movie @PrimaryKey(id) {
	// 	long id;
	// 	string title;
	// 	String director;
	// 	CastList cast;
	// }
	// ActorSet Set<Actor> @HashKey(actorId);
}

// Schemas built in code. The constructors validate what they build.
func ExampleObject() {
	movie, err := schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "title", Type: schema.String},
		{Name: "cast", Type: schema.Reference, ReferencedType: "CastList"},
	}, "id")
	if err != nil {
		panic(err)
	}
	fmt.Println(movie)

	_, err = schema.Object("Movie", []schema.Field{{Name: "cast", Type: schema.Reference}})
	fmt.Println(err)
	// Output:
	// Movie @PrimaryKey(id) {
	// 	long id;
	// 	string title;
	// 	CastList cast;
	// }
	// object schema Movie field cast reference type is required
}

// Map and set schemas with hash keys, which say how elements are looked up.
func ExampleMap() {
	byCountry, err := schema.Map("ReleaseDateByCountry", "Country", "Date", "code")
	if err != nil {
		panic(err)
	}
	tags, err := schema.Set("Tags", "String")
	if err != nil {
		panic(err)
	}
	fmt.Println(byCountry)
	fmt.Println(tags)
	// Output:
	// ReleaseDateByCountry Map<Country,Date> @HashKey(code);
	// Tags Set<String>;
}

// The schemas of Go struct types come from package write, which maps structs
// the way Java's object mapper maps classes. A Go string field is a reference
// to the type String unless it is tagged inline.
func Example_fromStructs() {
	type Movie struct {
		ID    int64    `hollow:"id,key"`
		Title string   `hollow:"title,inline"`
		Tags  []string `hollow:"tags,set"`
	}
	schemas, err := write.StructSchemas(Movie{})
	if err != nil {
		panic(err)
	}
	for _, s := range schemas {
		fmt.Println(s)
	}
	// Output:
	// String {
	// 	string value;
	// }
	// SetOfString Set<String> @HashKey(value);
	// Movie @PrimaryKey(id) {
	// 	long id;
	// 	string title;
	// 	SetOfString tags;
	// }
}

// Schemas evolve: a consumer that knows an older version of a type and a
// blob written with a newer one read the fields both have.
func ExampleCommonObject() {
	v1, _ := schema.Parse(`Movie { long id; string title; }`)
	v2, _ := schema.Parse(`Movie { long id; int year; string title; }`)
	common, err := schema.CommonObject(v2, v1)
	if err != nil {
		panic(err)
	}
	union, _ := schema.UnionObject(v1, v2)
	fmt.Println(common)
	fmt.Println(union)
	// Output:
	// Movie {
	// 	long id;
	// 	string title;
	// }
	// Movie {
	// 	long id;
	// 	string title;
	// 	int year;
	// }
}

// The binary form of a schema, as written in blobs, round-trips.
func ExampleReadBinary() {
	s, _ := schema.Set("ActorSet", "Actor", "actorId")
	var buf bytes.Buffer
	if err := schema.WriteBinary(&buf, s); err != nil {
		panic(err)
	}
	back, err := schema.ReadBinary(&buf)
	if err != nil {
		panic(err)
	}
	fmt.Println(back)
	// Output:
	// ActorSet Set<Actor> @HashKey(actorId);
}
