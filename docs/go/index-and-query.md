# Index and query

This page shows how to find records by key in Go instead of iterating over a
whole type: typed indexes over a generated API that follow the consumer,
unique and compound keys, hash indexes, lookups inside sets and maps by their
hash key, scans for occasional queries, and the generic indexes that work on
any state. After it you can create the indexes a service needs at startup and
query them per request.
{ .hn-lead }

[Indexes and queries](../concepts/indexes.md) explains the kinds of index and
the *field paths* they key on. All indexes here hold
[ordinals](../concepts/records-and-ordinals.md#ordinals) and read key values
from the data set itself, so they are small. A lookup takes no lock and
allocates nothing, except to encode a key string that is not ASCII.

## The data model

The examples use the model from the [Walkthrough](walkthrough.md): movies
with a primary key `id` and a set of actors, each with a primary key
`actorId`.

```go
type Movie struct {
	ID          int64   `hollow:"id,key"`
	Title       string  `hollow:"title,inline"`
	ReleaseYear int32   `hollow:"releaseYear"`
	Actors      []Actor `hollow:"actors,set"`
}
```

The data set holds three movies: The Matrix (1999), Event Horizon (1997) and
John Wick (2014); Keanu Reeves acts in two of them.

## Indexes that follow a consumer

Indexes are usually created once, when a service starts, over the generated
API's binding to the consumer (`movieapi.BindMovieAPI(c)`, see
the [Walkthrough](walkthrough.md#consuming-a-data-snapshot)). Such an
index follows the consumer: after each refresh it answers for the new
version, and the record handle it returns belongs to the API version in
which it found the key, so the record and the answer always agree.

```go
// movieIndexes are the indexes a service creates once, at startup, and shares
// between requests.
type movieIndexes struct {
	byID           *movieapi.MoviePrimaryKeyIndex
	byTitle        *api.UniqueKeyIndex[*movieapi.MovieAPI, movieapi.Movie]
	byTitleAndYear *api.UniqueKeyIndex[*movieapi.MovieAPI, movieapi.Movie]
	byActorName    *api.HashIndex[*movieapi.MovieAPI, movieapi.Movie]
}

func newMovieIndexes(movieAPI *api.Binding[*movieapi.MovieAPI]) (*movieIndexes, error) {
	byID, err := movieapi.NewMoviePrimaryKeyIndex(movieAPI)
	if err != nil {
		return nil, err
	}
	byTitle, err := movieapi.NewMovieUniqueKeyIndex(movieAPI, "title")
	if err != nil {
		return nil, err
	}
	byTitleAndYear, err := movieapi.NewMovieUniqueKeyIndex(movieAPI, "title", "releaseYear")
	if err != nil {
		return nil, err
	}
	byActorName, err := movieapi.NewMovieHashIndex(movieAPI, "actors.element.actorName")
	if err != nil {
		return nil, err
	}
	return &movieIndexes{byID, byTitle, byTitleAndYear, byActorName}, nil
}
```

`Close` stops an index from following the binding; call it when the index is
no longer needed, so that the consumer stops updating it:

```go
func (x *movieIndexes) Close() {
	x.byID.Close()
	x.byTitle.Close()
	x.byTitleAndYear.Close()
	x.byActorName.Close()
}
```

!!! differs "Differs from Java"
    In Java, an index follows the consumer only if you ask it to, and the
    lower-level indexes need extra work to survive a double snapshot (see
    [Keeping an index up to date](#keeping-an-index-up-to-date)). In Go,
    every index created over a binding follows it through deltas and
    snapshots alike.

The lookups below use these indexes:

```go
func lookups(w io.Writer, indexes *movieIndexes) {
	if movie, ok := indexes.byID.Find(6); ok {
		title, _ := movie.Title()
		fmt.Fprintln(w, "id 6:", title)
	}
	if movie, ok := indexes.byTitle.Find("John Wick"); ok {
		id, _ := movie.ID()
		fmt.Fprintln(w, "John Wick: id", id)
	}
	if movie, ok := indexes.byTitleAndYear.Find("The Matrix", 1999); ok {
		id, _ := movie.ID()
		fmt.Fprintln(w, "The Matrix (1999): id", id)
	}
	for movie := range indexes.byActorName.FindMatches("Keanu Reeves").All() {
		title, _ := movie.Title()
		fmt.Fprintln(w, "Keanu Reeves starred in", title)
	}
}
```

```text title="Output"
id 6: Event Horizon
John Wick: id 7
The Matrix (1999): id 1
Keanu Reeves starred in The Matrix
Keanu Reeves starred in John Wick
```

## Primary key indexes

The generator creates a typed index for each type that declares a primary
key: `NewMoviePrimaryKeyIndex` returns a `MoviePrimaryKeyIndex` whose `Find`
takes the key fields as typed arguments (`Find(id int64)`), so the compiler
checks them.

!!! note "One record per key"
    A primary key, or any unique key, should identify exactly one record. The
    producer does not enforce this: two different records with the same key
    are both published, and `Find` returns one of them.
    [Validate](validate.md#the-shipped-validators) shows how to reject
    such a state before it is announced.

## Unique keys over other fields

`New<Type>UniqueKeyIndex` indexes a type by any fields:
`NewMovieUniqueKeyIndex(movieAPI, "title")` above finds movies by title. Use
it when each key value identifies one record, as a primary key does, even if
the data model does not declare it as one.

A *compound* key lists several field paths, and a lookup gives a value for
each, in the same order: `byTitleAndYear.Find("The Matrix", 1999)`. An
integer field takes a value of any Go integer type, so an untyped constant,
an `int` or an `int32` all find an `int` field; a float field takes a
`float32` or a `float64`.

These indexes are [`api.UniqueKeyIndex`][api.UniqueKeyIndex] values. Besides
`Find`, they have single-field lookups that avoid boxing the key
(`FindInt64`, `FindString`, ...).

## Hash indexes

When a key matches many records, use a hash index.
`NewMovieHashIndex(movieAPI, "actors.element.actorName")` indexes movies by
the names of their actors, and `FindMatches` returns every movie with an
actor of that name, in ordinal order. A hash index can match on several
field paths; matches must then agree on all of them.

The typed hash index ([`api.HashIndex`][api.HashIndex]) returns records of
the indexed type. Java's hash index can also *select* a different type than
the one it queries, for example the actors of movies with a given title. In
Go, that is what the generic [`index.HashIndex`][index.HashIndex] does: it
takes a select path besides the match paths, and returns ordinals, which you
read through a generated API of the same version:

```go
func actorsOf(w io.Writer, current *movieapi.MovieAPI, title string) error {
	actorsByTitle, err := index.NewHashIndex(current.Engine(), "Movie", "actors.element", "title")
	if err != nil {
		return err
	}
	for ordinal := range actorsByTitle.FindMatches(title).All() {
		name, _ := current.Actor(ordinal).ActorName()
		fmt.Fprintln(w, title, "stars", name)
	}
	return nil
}
```

```text title="Output"
Event Horizon stars Laurence Fishburne
Event Horizon stars Sam Neill
```

This index is built over one version, the one `current` reads, so its
ordinals and the API agree. Building the index for each request costs time
proportional to the type's size, so keep it for occasional queries.

An index of package `index` can also follow a consumer
(`ListenForDeltaUpdates`). Its ordinals then belong to whichever version it
held at the time of the lookup, so read them through the state the result
carries, never through a state taken separately, which a refresh may have
moved on: `HashMatches.State()` and, for a unique or primary key,
`UniqueKey.FindMatch` (whose `Match.State()` goes with the ordinal) return an
[`index.State`][index.State], the version and the engine the lookup answered
from. The typed indexes of a generated API do this for you: their records
belong to the API version the key was found in
([Indexes that follow a consumer](#indexes-that-follow-a-consumer)).
`api.NewHashIndexSelect` is the typed counterpart of a hash index with a
select path, such as the one above (Java's `HashIndexSelect`).

## Field paths

The field paths of unique and primary keys follow references between object
types and expand a path that ends at a single-field type (`title` and
`title.value` are the same for a referenced `String`); the paths of hash
indexes pass through lists, sets and maps with `element`, `key` and `value`,
and are never expanded. [Field paths](../concepts/indexes.md#field-paths)
gives the rules in full. Data written by the Go producer from structs holds
enums as types with the single field `_name`, as Java's object mapper writes
them, so the path to an enum field `rating` is `rating._name`.

## Hash keys

A set or map type can declare a *hash key*: the fields of its elements (for
a map, of its keys) by which they are hashed. Each set then works like a
small primary key index over its elements. In the generated API, a set's
`Find` looks an element up by its hash key:

```go
func findInSet(w io.Writer, movie movieapi.Movie, actorID int64) {
	actors, ok := movie.Actors()
	if !ok {
		return // the movie has no set of actors
	}
	if actor, ok := actors.Find(actorID); ok {
		name, _ := actor.ActorName()
		fmt.Fprintln(w, "found in the cast:", name)
	}
}
```

```text title="Output"
found in the cast: Carrie-Anne Moss
```

A generated map has `FindKey`, `FindValue` and `FindEntry`, which look an
entry up by the hash key of its key. The rules for a hash key's field paths
are those of a primary key, starting from the element type (for a map, the
key type). If several elements of one set have the same hash key, a lookup
returns one of them.

When a data model is declared with Go structs, a set or map whose elements
(keys) are structs with a primary key is hashed by that primary key, as
Java's object mapper does: `SetOfActor` above is hashed by `actorId`. The
`hash` tag option declares another hash key, as Java's `@HollowHashKey` does
([Hash keys](model-data.md#hash-keys)); a data model in
[schema text](model-data.md#schema-text) declares it with `@HashKey(...)`.

Package `read` offers the same lookups without a generated API:
[`read.SetState.FindElement`][read.SetState.FindElement] and
[`read.MapState.FindEntry`][read.MapState.FindEntry].

## Scanning

Every index on this page answers in constant time but must be built first.
For occasional queries, such as a debugging tool or an admin page, scanning
the data set can be simpler. Package [`query`][query] has scans over a
[`read.Engine`][read.Engine]: `FieldEquals` matches one field path of one
type, and `FieldMatchAll` matches a field of a given name in every object
type, comparing the value given as text with the field's value:

```go
func scan(w io.Writer, engine read.Engine) error {
	matches, err := query.FieldMatchAll(engine, "actorName", "Ian McShane")
	if err != nil {
		return err
	}
	for _, m := range matches {
		fmt.Fprintln(w, "match:", m.Type, m.Ordinal)
	}
	return nil
}
```

```text title="Output"
match: Actor 5
```

A scan reads every record of the types it covers, so its cost grows with
the data set. `query.PrimaryKey` and `query.Unique` look one key up, but
build a new index on every call; keep an index instead when you look keys up
more than once. The same scans are available from the command line, see
[Tools](tools.md#hollow-query).

## Nulls and mismatched keys

Lookups follow Java's results, with one
[difference in error handling](../concepts/indexes.md#nulls): where Java
throws, Go finds nothing. A lookup with the wrong number of values, a
value of a type the field cannot take, or `nil` for most field types returns
no match. `CheckKey` on a [`index.UniqueKey`][index.UniqueKey] tells why a key
cannot be looked up. A null `int` or `long` field is indexed under the value
Hollow reads it as (`math.MinInt32` or `math.MinInt64`), as in Java.

## Generic indexes

Package [`index`][index] holds the indexes the generated API's typed indexes
are built on. They work on any [`read.Engine`][read.Engine], without
generated code (in a tool, or on a state read with the
[state engines](state-engines.md)), and return ordinals.

### Primary and unique keys

[`index.NewPrimaryKey`][index.NewPrimaryKey] indexes a type by the primary
key its schema declares:

```go
func findByPrimaryKey(w io.Writer, readEngine read.Engine) error {
	idx, err := index.NewPrimaryKey(readEngine, "Movie")
	if err != nil {
		return err
	}
	movieAPI := movieapi.NewMovieAPI(readEngine)
	if ordinal, ok := idx.Find(2); ok {
		title, _ := movieAPI.Movie(ordinal).Title()
		fmt.Fprintln(w, "Found movie:", title)
	}
	return nil
}
```

```text title="Output"
Found movie: Beasts of No Nation
```

[`index.NewUniqueKey`][index.NewUniqueKey] indexes a type by any field paths
(Java's `HollowPrimaryKeyIndex` with explicit fields). A key should identify
one record; `ContainsDuplicates` and `DuplicateKeys` report the keys that do
not, each once with the number of records that share it:

```go
func findByCompoundKey(w io.Writer, readEngine read.Engine) error {
	idx, err := index.NewUniqueKey(readEngine, "Movie", "title", "releaseYear")
	if err != nil {
		return err
	}
	if idx.ContainsDuplicates() {
		for _, dup := range idx.DuplicateKeys(10) {
			fmt.Fprintln(w, "duplicate key:", dup.Key, "records:", dup.Count)
		}
	}
	if ordinal, ok := idx.Find("Event Horizon", 1997); ok {
		fmt.Fprintln(w, "Event Horizon (1997) is ordinal", ordinal)
	}
	return nil
}
```

```text title="Output"
Event Horizon (1997) is ordinal 1
```

`Find` returns the ordinal and whether a record has the key; `Require`
returns an error instead of `false`. The single-field lookups `FindInt64`,
`FindString` and so on avoid boxing the key.

### Hash indexes

[`index.NewHashIndex`][index.NewHashIndex] takes the queried type, a select
path (`""` selects the queried records themselves) and one or more match
paths. Here movies are matched by the ids of their actors:

```go
func findByActor(w io.Writer, readEngine read.Engine) error {
	idx, err := index.NewHashIndex(readEngine, "Movie", "", "actors.element.actorId")
	if err != nil {
		return err
	}
	movieAPI := movieapi.NewMovieAPI(readEngine)
	matches := idx.FindMatches(102)
	fmt.Fprintln(w, "Matches:", matches.Len())
	for ordinal := range matches.All() {
		title, _ := movieAPI.Movie(ordinal).Title()
		fmt.Fprintln(w, "Starred in:", title)
	}
	return nil
}
```

```text title="Output"
Matches: 2
Starred in: The Matrix
Starred in: Event Horizon
```

`FindMatches` returns the selected ordinals in ascending order, without
copying them; the result stays valid after the index moves on. A select path
other than `""` returns records of another type; see
[Hash indexes](#hash-indexes).

## Keeping an index up to date

An index reads the state it was built on, which never changes, so it keeps
answering for that state however the consumer moves on. To follow a consumer
instead, call `ListenForDeltaUpdates`:

```go
func followConsumer(c *consumer.Consumer) (*index.PrimaryKey, error) {
	idx, err := index.NewPrimaryKey(c.Engine(), "Movie")
	if err != nil {
		return nil, err
	}
	if err := idx.ListenForDeltaUpdates(c); err != nil {
		return nil, err
	}
	return idx, nil // call idx.DetachFromDeltaUpdates() when done with it
}
```

The index then moves to each state the consumer reaches, deltas and snapshots
alike; lookups during an update see the index before or after it, never a
mix. Java's lower-level indexes follow deltas only and need extra code for
double snapshots; the Go ones need none.

A unique key index applies a delta's removed and added records to a copy of
its table, as Java's does with delta updates enabled, and rebuilds itself
after a snapshot or when a delta changes too much of the type. A hash index
rebuilds itself after every transition, as Java's does. An update that fails
leaves the index as it was, and `LifecycleError` reports it.
`DetachFromDeltaUpdates` stops following the consumer; call it when the index
is no longer needed, or the consumer keeps it alive and keeps updating it.

!!! note "Reading what a following index found"
    An index that follows a consumer returns ordinals of whichever state it
    held at the time of the lookup. Read them through the state the result
    carries (`HashMatches.State()`, or `UniqueKey.FindMatch` and
    `Match.State()`), not through `c.Engine()` taken separately. With a
    generated API, use its typed indexes instead: they return records of the
    API version the key was found in (see
    [Indexes that follow a consumer](#indexes-that-follow-a-consumer)).
