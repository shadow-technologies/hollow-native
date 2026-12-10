# Read data

A consumer holds a data set in Hollow's compact encoding, not as Go structs.
This page shows the two ways to read it: through the API `hollow-codegen`
generates for a data model, and generically through package `read`, which
needs no generated code. After it you can generate an API, know what the
generated code contains and what each call costs, and tell when the generic
API is the better choice.
{ .hn-lead }

Both read *records* of *types* as described in
[Data model and schemas](../concepts/data-model.md), and address records by
[ordinal](../concepts/records-and-ordinals.md#ordinals).

## Generating the API

The generator, `hollow-codegen`, reads the data model as Hollow schema text
([Schema language](../reference/schema-language.md)).
[`write.StructSchemas`][write.StructSchemas] renders the schemas of Go structs
as that text ([Walkthrough](walkthrough.md#generating-a-consumer-api) shows a
function that writes the file). Generate the API from it into a package of
your module, here `movieapi`:

```bash
go run github.com/shadow-technologies/hollow-native/go/cmd/hollow-codegen \
    --api-name MovieAPI -o movieapi/api_gen.go movieapi movie.hollow
```

A `go:generate` directive keeps the command next to the code; the examples
of this site use this one, in the directory that holds `movie.hollow`:

```go
//go:generate go run ../../cmd/hollow-codegen --api-name MovieAPI -o movieapi/api_gen.go movieapi movie.hollow
```

`hollow-codegen` also accepts a Go file (`--go-source`, with `--go-type` to
select structs). It type-checks the file's package and maps the structs with
the producer's own mapping (the implementation behind `write.StructSchemas`),
so the API matches what the producer writes. The one restriction: a method
such as `HollowTypeName` or `HollowPrimaryKey` must be declared in that
package and return a constant (or a `[]string` literal of constants), because
the command reads it without running it. [`codegen.Generate`][codegen.Generate]
does the same from Go code.

## The generated API

For each type of the data model, the generated file holds:

| Generated | Java counterpart | What it is |
| --- | --- | --- |
| `MovieAPI`, `NewMovieAPI(engine)` | `MovieAPI` | The API of one state |
| `BindMovieAPI(c)` | `withGeneratedAPIClass`, `getAPI()` | A binding that follows a consumer |
| `Movie` | `Movie` (a `HollowObject`) | A record handle with a getter per field |
| `SetOfActor` | `SetOfActor` (a `HollowSet`) | A collection handle |
| `a.Movie(ordinal)`, `a.AllMovie()` | `getMovie(ordinal)`, `getAllMovie()` | A record by ordinal, every record |
| `a.MovieTypeAPI()`, `MovieTypeAPI` | `getMovieTypeAPI()`, `MovieTypeAPI` | The type API |
| `NewMoviePrimaryKeyIndex` | `Movie.uniqueIndex`, `MoviePrimaryKeyIndex` | The typed primary key index |
| `NewMovieUniqueKeyIndex`, `NewMovieHashIndex` | `UniqueKeyIndex.from`, `HashIndex.from` | Indexes over other fields |

`codegen.NamesOf` lists every identifier the generator gives a data model,
for tools that write code against a generated API.

### Record handles

A record handle such as `Movie` is a small value: a pointer to its type's
state, a pointer to its type API, and an ordinal. Getting a handle allocates
nothing, and reading a field reads the encoded data in place. Each getter
returns the value and whether the field is set; a null field, or a field the
data does not have, returns `ok == false`. A reference returns the handle of
the referenced record, and a collection handle iterates its elements:

```go
func printCast(w io.Writer, movie movieapi.Movie) {
	title, _ := movie.Title()
	actors, ok := movie.Actors()
	if !ok {
		fmt.Fprintln(w, title, "has no cast")
		return
	}
	fmt.Fprintf(w, "%s (%d actors):\n", title, actors.Len())
	for actor := range actors.All() {
		name, _ := actor.ActorName()
		fmt.Fprintln(w, "-", name)
	}
}
```

```text title="Output"
Event Horizon (2 actors):
- Laurence Fishburne
- Sam Neill
```

!!! note "Hollow objects are hollow"
    The name Hollow comes from these handles: they look like records with
    fields, but hold no data of their own; each getter reads the data set.

Conventions of the generated code:

* Getters have no `get` prefix by default (`Title`, not `GetTitle`); the
  generator's `--getter-prefix Get` adds one, and `--boolean-is-prefix`
  names boolean getters `IsX`. Field and type names are export-cased word by
  word (a lower-case letter followed by an upper-case one starts a word), and
  Go's common initialisms are written in capitals: the field `id` gives
  `ID()`, `actorId` gives `ActorID()`, `homepageUrl` gives `HomepageURL()`.
  Two names that come out the same are told apart by a trailing underscore
  (see `codegen.Names`).
* A string field also gets `IsTitleEqual(s)`, which compares without
  building a Go string.
* A reference to a type with a single field (Java's `String { string value; }`)
  also gets a shortcut that returns the value, such as `TitleAsString()`.
* Lists have `Len`, `Get(i)`, `All` and `Values`; sets have `All`, `Contains`
  and, with a hash key, `Find`; maps have `All`, `Keys`, `Values`, `Get` and,
  with a hash key, `FindKey`, `FindValue` and `FindEntry`. Sets and maps
  iterate in Hollow's bucket order, as in Java.
* Names that collide with Go keywords, with each other, or with the handles'
  own methods (`Ordinal`, `API`, `TypeAPI`) get a trailing underscore.

### Handles and versions

A handle stays valid for as long as the API value it came from, and an API
value reads one version however the consumer moves on. A handle is therefore
safe to keep for the length of a request, and reading it never sees a
partially applied delta. Do not cache handles for longer than that: the
version behind them stays in memory as long as they are reachable. Java
needed [object longevity](consume.md#consistent-reads) to make long
held references safe; in Go they are safe by construction, at the cost of the
memory they retain.

### The type API

A type API (`MovieTypeAPI`) covers a type's records by ordinal: `Get`, `All`,
`Count`, `MaxOrdinal`, `IsPopulated`, and `State`, which returns the type's
[`read.ObjectState`][read.ObjectState].

```go
func countMoviesFrom(movieAPI *movieapi.MovieAPI, year int32) int {
	movies := movieAPI.MovieTypeAPI()
	n := 0
	for movie := range movies.All() {
		if y, ok := movie.ReleaseYear(); ok && y == year {
			n++
		}
	}
	return n
}
```

In Java the type API also reads fields by ordinal, to avoid allocating a
`HollowObject` per record in tight loops. Go handles allocate nothing, so the
generated type API has no field accessors; iterate handles instead. (With
Go 1.23 a `for range` loop over a generated iterator allocates a few small
objects for its loop body; Go 1.24 and later allocate nothing.)

## The generic API

Package [`read`][read] reads any data set by type and field names, with no
generated code; it is Java's generic object API (`GenericHollowObject` and
friends) in a lower-level form. [`read.Engine.Type`][read.Engine.Type] returns
a type's state; an object state reads fields by name or by position, a list
or set state iterates element ordinals, and a map state iterates key and value
ordinals:

```go
func printCastGeneric(w io.Writer, engine read.Engine, movieOrdinal int32) error {
	movies, ok1 := engine.Type("Movie")
	sets, ok2 := engine.Type("SetOfActor")
	actors, ok3 := engine.Type("Actor")
	if !ok1 || !ok2 || !ok3 {
		return fmt.Errorf("the data model has no movies with actors")
	}
	title, _ := movies.Object.ReadString(movieOrdinal, "title")
	set, ok := movies.Object.ReadOrdinal(movieOrdinal, "actors")
	if !ok {
		return nil // null: no cast
	}
	for actor := range sets.Set.Values(set) {
		name, _ := actors.Object.ReadString(actor, "actorName")
		fmt.Fprintln(w, title, "stars", name)
	}
	return nil
}
```

```text title="Output"
Event Horizon stars Laurence Fishburne
Event Horizon stars Sam Neill
```

Reading a field by name looks its position up each time. In a loop over many
records, look the position up once with `FieldIndex` and use the `ByIndex`
methods, which cost what a generated getter costs:

```go
func sumReleaseYears(engine read.Engine) (int64, error) {
	movies, ok := engine.Type("Movie")
	if !ok {
		return 0, fmt.Errorf("no Movie type")
	}
	year := movies.Object.FieldIndex("releaseYear")
	var sum int64
	for ordinal := range movies.Object.Ordinals() {
		if y, ok := movies.Object.ReadIntByIndex(ordinal, year); ok {
			sum += int64(y)
		}
	}
	return sum, nil
}
```

The generic API suits tools, data models that are only known at run time,
and code that reads a few fields of a large model. For application code the
generated API is easier to use correctly, since the compiler checks type and
field names that the generic API only finds out about at run time.

[`stringifier`](tools.md#printing-records) renders a record of any type as
JSON or text, which is often all a tool needs.
