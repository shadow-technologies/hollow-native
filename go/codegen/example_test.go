// SPDX-License-Identifier: Apache-2.0

package codegen_test

import (
	"bytes"
	"fmt"
	"go/ast"
	"go/parser"
	"go/token"

	"github.com/shadow-technologies/hollow-native/go/codegen"
	"github.com/shadow-technologies/hollow-native/go/codegen/internal/movieapi"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// Generate turns schemas into the Go source of a typed API. Here the
// example lists the exported types and functions of the generated file.
func Example() {
	schemas, err := schema.ParseAll(`
		Movie @PrimaryKey(id) { long id; string title; ListOfActor cast; }
		Actor { string name; }
		ListOfActor List<Actor>;
	`)
	if err != nil {
		panic(err)
	}
	src, err := codegen.Generate(schemas, codegen.Config{Package: "movies", APIName: "MovieAPI"})
	if err != nil {
		panic(err)
	}

	file, err := parser.ParseFile(token.NewFileSet(), "api_gen.go", src, 0)
	if err != nil {
		panic(err)
	}
	for _, decl := range file.Decls {
		switch d := decl.(type) {
		case *ast.FuncDecl:
			if d.Recv == nil && d.Name.IsExported() {
				fmt.Println("func", d.Name)
			}
		case *ast.GenDecl:
			for _, spec := range d.Specs {
				if t, ok := spec.(*ast.TypeSpec); ok && t.Name.IsExported() {
					fmt.Println("type", t.Name)
				}
			}
		}
	}
	// Output:
	// type MovieAPI
	// func NewMovieAPI
	// func BindMovieAPI
	// type ActorTypeAPI
	// type Actor
	// type ListOfActorTypeAPI
	// type ListOfActor
	// type MovieTypeAPI
	// type Movie
	// func NewActorUniqueKeyIndex
	// func NewActorHashIndex
	// type MoviePrimaryKeyIndex
	// func NewMoviePrimaryKeyIndex
	// func NewMovieUniqueKeyIndex
	// func NewMovieHashIndex
}

// NamesOf reports the Go names of a data model's types and fields, for tools
// that write code against a generated API.
func ExampleNamesOf() {
	schemas, err := schema.ParseAll(`
		Movie @PrimaryKey(movie_id) { long movie_id; string title; boolean adult; }
	`)
	if err != nil {
		panic(err)
	}
	names, err := codegen.NamesOf(schemas, codegen.Config{Package: "movies", BooleanIsPrefix: true})
	if err != nil {
		panic(err)
	}
	fmt.Println(names.API, names.NewAPI, names.BindAPI)
	movie := names.Types[0]
	fmt.Println(movie.Handle, movie.Getters, movie.NewPrimaryKeyIndex)
	// Output:
	// HollowAPI NewHollowAPI BindHollowAPI
	// Movie [MovieID Title IsAdult] NewMoviePrimaryKeyIndex
}

// A generated API reads sets and maps through their hash keys. movieapi is
// generated from a data model in which
//
//	SetOfTag Set<Tag> @HashKey(name);
//	MapOfStringToAward Map<String, Award> @HashKey(value);
//	SetOfAward Set<Award> @HashKey(year, category);
//
// so a set of tags is searched by name, a map of awards by its string key,
// and a set of awards by year and category.
func Example_hashKeyLookups() {
	type Tag struct {
		Name   string `hollow:"name"`
		Weight int32  `hollow:"weight"`
	}
	type Award struct {
		Year     int32  `hollow:"year,key"`
		Category string `hollow:"category,key"`
	}
	type Movie struct {
		ID     int64            `hollow:"id,key"`
		Tags   []Tag            `hollow:"tags,set,hash=name"`
		Awards map[string]Award `hollow:"awards"`
		Honors []Award          `hollow:"honors,set"`
	}
	engine := write.New()
	_, err := write.AddStruct(engine, Movie{
		ID:     1,
		Tags:   []Tag{{"cyberpunk", 10}, {"action", 7}},
		Awards: map[string]Award{"oscar": {2000, "Visual Effects"}},
		Honors: []Award{{2000, "Visual Effects"}, {2000, "Film Editing"}},
	})
	if err != nil {
		panic(err)
	}
	var snapshot bytes.Buffer
	if err := engine.WriteSnapshot(&snapshot); err != nil {
		panic(err)
	}
	state, err := read.ReadSnapshot(&snapshot)
	if err != nil {
		panic(err)
	}

	movie := movieapi.NewMovieAPI(state).Movie(0)
	tags, _ := movie.Tags()
	if tag, ok := tags.Find("action"); ok {
		weight, _ := tag.Weight()
		fmt.Println("action", weight)
	}
	awards, _ := movie.Awards()
	if award, ok := awards.FindValue("oscar"); ok {
		category, _ := award.CategoryAsString()
		fmt.Println("oscar", category)
	}
	honors, _ := movie.Honors()
	_, ok := honors.Find(2000, "Film Editing")
	fmt.Println(ok)
	// Output:
	// action 7
	// oscar Visual Effects
	// true
}
