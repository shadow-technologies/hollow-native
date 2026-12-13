# hollow-native/go

A native Go implementation of [Hollow](https://hollow.how), Netflix's format
for disseminating in-memory data sets from a single producer to many
consumers. A producer publishes each version of a data set as blobs (a
snapshot, and deltas between versions); consumers keep the whole data set in
memory, refresh by applying deltas, and read it with indexes and a typed API
generated from the data model. This implementation reads and writes the same
blobs as Java Hollow, so Go and Java producers and consumers can be mixed.

**Status: alpha, version 0.** The API may still change between minor
versions (v0.1 to v0.2); patch releases never break it. The data format does
not change: every release reads and writes what Java Hollow does. Versions,
and what each promises, are described in
[RELEASING.md](https://github.com/shadow-technologies/hollow-native/blob/main/RELEASING.md);
changes are listed in the [changelog](CHANGELOG.md).
Compatibility with Java Hollow is what the parity suite checks: it runs this
implementation and Java Hollow over the same scenarios and compares the
results ([parity suite](https://github.com/shadow-technologies/hollow-native/blob/main/parity/README.md), open differences in
[`parity/known-gaps/go.txt`](https://github.com/shadow-technologies/hollow-native/blob/main/parity/known-gaps/go.txt), status by area in
[the compatibility matrix](https://github.com/shadow-technologies/hollow-native/blob/main/docs/compatibility/status.md)).

How far to trust it: this is new code. It has not yet run in a production
service. It was written with AI assistance (Anthropic's Claude), and no
person has reviewed it line by line. What stands behind it is the parity
suite, and code reviews by separate AI agents whose findings were fixed with
tests. Try it against your own data before you depend on it: a consumer
running next to a Java one, compared by checksum, is a cheap way to do that.

## Installation

The module path is `github.com/shadow-technologies/hollow-native/go`; its
versions are tagged `go/vX.Y.Z` in the repository. It needs Go 1.23 or later
(the oldest Go version the code needs) and has no dependencies outside the
standard library.

```bash
go get github.com/shadow-technologies/hollow-native/go@latest
go install github.com/shadow-technologies/hollow-native/go/cmd/hollow-codegen@latest
```

## Example

A producer publishes a version; a consumer loads it and finds a record by
its primary key:

```go
type Movie struct {
	ID    int64  `hollow:"id,key"`
	Title string `hollow:"title,inline"`
}

ctx := context.Background()
publisher := producer.NewInMemoryPublisher()
p, err := producer.New(publisher)
if err != nil {
	log.Fatal(err)
}
version, err := p.RunCycle(ctx, func(state *producer.WriteState) error {
	_, err := state.Add(Movie{ID: 1, Title: "The Matrix"})
	return err
})
if err != nil {
	log.Fatal(err)
}

c, err := consumer.New(publisher.Retriever())
if err != nil {
	log.Fatal(err)
}
if err := c.RefreshTo(ctx, version); err != nil {
	log.Fatal(err)
}
byID, err := index.NewPrimaryKey(c.Engine(), "Movie")
if err != nil {
	log.Fatal(err)
}
ordinal, _ := byID.Find(int64(1))
movies, _ := c.Engine().Type("Movie")
title, _ := movies.Object.ReadString(ordinal, "title")
fmt.Println(title) // The Matrix
```

In production the publisher and retriever are a blob store (the filesystem
ones of packages `producer` and `consumer`, or your own S3 or HTTP store),
and records are read through a typed API generated with `hollow-codegen`.
The walkthrough below covers the whole lifecycle.

## Packages

| Package | What it does | Java counterpart |
|---|---|---|
| [`producer`](./producer) | runs cycles: populate, publish, check, validate, announce | `HollowProducer` |
| [`producer/validation`](./producer/validation) | the validators Java ships | `...producer.validation` |
| [`consumer`](./consumer) | loads and refreshes a data set from a blob store | `HollowConsumer` |
| [`read`](./read) | read states: loading blobs, reading records, hash-key lookups | `HollowReadStateEngine` |
| [`write`](./write) | write states, blobs, the Go struct mapping | `HollowWriteStateEngine`, `HollowObjectMapper` |
| [`index`](./index) | primary key, unique key and hash indexes | `HollowPrimaryKeyIndex`, `HollowHashIndex` |
| [`codegen`](./codegen), [`cmd/hollow-codegen`](./cmd/hollow-codegen) | generates a typed API | `HollowAPIGenerator` |
| [`api`](./api) | runtime of generated APIs, typed indexes | `HollowAPI`, `UniqueKeyIndex` |
| [`schema`](./schema) | schemas, the schema language | `HollowSchema`, `HollowSchemaParser` |
| [`blob`](./blob) | blob headers, names, compression, announcements | `HollowBlobHeader`, `BlobCompressor` |
| [`query`](./query), [`cmd/hollow-query`](./cmd/hollow-query) | one-off lookups | `HollowFieldMatchQuery` |
| [`diff`](./diff), [`history`](./history) | compare two states | `HollowDiff` |
| [`checksum`](./checksum) | state checksums | `HollowChecksum` |
| [`stringifier`](./stringifier), [`traverse`](./traverse) | render and walk records | `HollowRecordStringifier` |
| [`hollowtest`](./hollowtest) | test helpers: read states and consumers over in-memory blobs, from structs | hollow-test: `HollowReadStateEngineBuilder`, `TestHollowConsumer` |

Every package's documentation (`go doc`, or pkg.go.dev) has an overview,
the Java classes it corresponds to, and runnable examples.

## Documentation

The documentation site lives in [`docs/`](https://github.com/shadow-technologies/hollow-native/blob/main/docs/index.md) at the
repository root. Good starting points:
[Getting Started](https://github.com/shadow-technologies/hollow-native/blob/main/docs/go/walkthrough.md),
[Coming from Java](https://github.com/shadow-technologies/hollow-native/blob/main/docs/go/from-java.md) (Java classes and their Go
counterparts), the [compatibility matrix](https://github.com/shadow-technologies/hollow-native/blob/main/docs/compatibility/status.md)
and the [glossary](https://github.com/shadow-technologies/hollow-native/blob/main/docs/reference/glossary.md).

## Walkthrough

This walkthrough uses one model and one dataset through the full lifecycle.
`blobDir` is the directory the producer publishes to (for example
`/var/lib/hollow/blobs`) and `cacheDir` a consumer's local copy of it. The
walkthrough is compiled and run by `internal/readme/readme_test.go`, which
holds every Go snippet below.

1. define a model and sample data
2. publish a snapshot
3. generate a typed API
4. read/query data
5. publish next state (delta chain)
6. keep consumer/indexes fresh
7. restore producer at startup

## Core concepts

- A producer publishes immutable dataset versions.
- Each cycle adds the full current dataset; deltas are derived automatically.
- A consumer loads a snapshot, then applies deltas as new versions appear.

## 1) Define a model and sample data

```go
type MovieRecord struct {
	ID          int64  `hollow:"id,key"`
	Title       string `hollow:"title,inline"`
	ReleaseYear int32  `hollow:"releaseYear"`
}

var moviesV1 = []MovieRecord{
	{ID: 1, Title: "The Matrix", ReleaseYear: 1999},
	{ID: 2, Title: "Beasts of No Nation", ReleaseYear: 2015},
	{ID: 3, Title: "Pulp Fiction", ReleaseYear: 1994},
}

var moviesV2 = []MovieRecord{
	{ID: 1, Title: "The Matrix", ReleaseYear: 1999},
	{ID: 2, Title: "Beasts of No Nation", ReleaseYear: 2015},
	{ID: 4, Title: "Goodfellas", ReleaseYear: 1990},
	{ID: 5, Title: "Inception", ReleaseYear: 2010},
}
```

`inline` stores the title in each record. Without it a `string` field is, as
with Java's object mapper, a reference to a shared `String` type that stores
each distinct value once (see the
[Data Modeling](https://github.com/shadow-technologies/hollow-native/blob/main/docs/go/model-data.md)
page).

## 2) Publish a snapshot from the model

```go
publisher, err := producer.NewFilesystemPublisher(blobDir)
if err != nil {
	log.Fatal(err)
}
announcer, err := producer.NewFilesystemAnnouncer(blobDir)
if err != nil {
	log.Fatal(err)
}
p, err := producer.New(
	publisher,
	producer.WithAnnouncer(announcer),
	producer.WithValidator(producer.NamedValidator("not-empty", func(_ context.Context, s *producer.ReadState) error {
		if t, ok := s.Engine.Type("MovieRecord"); !ok || t.Object.PopulatedCount() == 0 {
			return errors.New("no movies")
		}
		return nil
	})),
)
if err != nil {
	log.Fatal(err)
}
if err := p.InitializeDataModelFromStructs(MovieRecord{}); err != nil {
	log.Fatal(err)
}

publish := func(movies []MovieRecord) (int64, error) {
	return p.RunCycle(context.Background(), func(state *producer.WriteState) error {
		for _, movie := range movies {
			if _, err := state.Add(movie); err != nil {
				return err
			}
		}
		return nil
	})
}

version1, err := publish(moviesV1)
if err != nil {
	log.Fatal(err)
}
```

`state.Add(movie)` is Java's `state.add(movie)`: the struct and everything it
references (nested structs, slices, maps) are added. The filesystem publisher
and announcer write Hollow's standard layout (`snapshot-<v>`,
`delta-<from>-<to>`, `reversedelta-<from>-<to>`, `header-<v>`,
`announced.version`), each file atomically. A cycle whose validation fails
publishes nothing that is announced, and the next cycle continues from the last
announced state.

## 3) Choose your API path

You do **not** always need both a Go struct and a `.hollow` file.

- Struct-first path: use `state.Add(movie)` plus the generic `read`/`index`
  APIs.
- Generated typed API path: run `hollow-codegen` from either Go structs
  (single source) or a `.hollow` schema file. This is Java's generated API
  (`HollowAPIGenerator`): one API type for the data set, a record handle per
  type with a getter per field, typed references, lists, sets and maps, and
  typed indexes.

### Option A (single source): generate typed API directly from Go structs

`--go-source` type-checks the file's package and maps the selected structs
with the producer's own struct mapping (the implementation behind
`write.StructSchemas`), so the generated API reads exactly what
`state.Add` writes. Methods that configure the mapping (`HollowTypeName`,
`HollowPrimaryKey`, `HollowNumShards`) must be declared in that package and
return a constant, because the command reads them without running them.

```bash
go run ./cmd/hollow-codegen --go-source ./internal/models/movie.go --go-type MovieRecord --api-name MovieAPI -o ./internal/movieapi/api_gen.go movieapi
```

Example `go:generate` in your model file:

```go
//go:generate go run github.com/shadow-technologies/hollow-native/go/cmd/hollow-codegen@latest --go-source ./movie.go --go-type MovieRecord --api-name MovieAPI -o ../movieapi/api_gen.go movieapi
```

### Option B: generate typed API from explicit `.hollow` schema text

Create `./schemas/movie.hollow`:

```txt
MovieRecord @PrimaryKey(id) {
	long id;
	string title;
	int releaseYear;
}
```

Then run:

```bash
go run ./cmd/hollow-codegen --api-name MovieAPI -o ./internal/movieapi/api_gen.go movieapi ./schemas/movie.hollow
```

Use explicit `.hollow` schemas when you want stricter schema control or when
your model needs collection/reference layouts that are better expressed in
schema text. Other options: `--getter-prefix Get` (Java-style `GetTitle()`),
`--boolean-is-prefix` (`IsAdult()` for boolean fields).

### What is generated

For a data model with a `Movie` type the file holds (Java names in
parentheses):

| Go | Java |
|---|---|
| `MovieAPI`, `NewMovieAPI(engine)` | `MovieAPI` (a `HollowAPI`) |
| `BindMovieAPI(consumer)` returning `*api.Binding[*MovieAPI]`; `Current()` | `withGeneratedAPIClass(MovieAPI.class)`, `consumer.getAPI()` |
| `a.Movie(ordinal)`, `a.AllMovie()`, `a.MovieTypeAPI()` | `getMovie(ordinal)`, `getAllMovie()`, `getMovieTypeAPI()` |
| `Movie` handle: `m.Title() (string, bool)`, `m.Lead() (Actor, bool)`, `m.IsTitleEqual(s)` | `Movie`: `getTitle()`, `getLead()`, `isTitleEqual(s)` |
| list `l.Len()`, `l.Get(i)`, `l.All()`, `l.Values()` | `HollowList`: `size()`, `get(i)`, iterator |
| set `s.All()`, `s.Contains(e)`, `s.Find(key...)` | `HollowSet`: iterator, `contains`, `findElement` |
| map `m.All()`, `m.Keys()`, `m.Values()`, `m.Get(k)`, `m.FindKey/FindValue/FindEntry(key...)` | `HollowMap`: `entrySet`, `get`, `findKey/findValue/findEntry` |
| `NewMoviePrimaryKeyIndex(b)`, `idx.Find(id)` | `Movie.uniqueIndex(consumer)` / `MoviePrimaryKeyIndex.findMatch` |
| `NewMovieUniqueKeyIndex(b, paths...)`, `NewMovieHashIndex(b, paths...)` | `UniqueKeyIndex.from(...)`, `HashIndex.from(...)` |

Conventions:

- Getters have no `get` prefix (unless `--getter-prefix` is set) and return
  `(value, ok)`; `ok` is false for null, where Java's boxed getter
  (`getReleaseYearBoxed()`) returns null and its primitive getter returns
  Hollow's null sentinel. References return `(handle, ok)` likewise.
- A reference to a type with a single scalar field (Hollow's `String {
  string value; }`) also gets a shortcut, `TitleAsString() (string, bool)`.
- Handles are small values (the type's state, its type API and an ordinal).
  They allocate nothing, and stay valid for as long as the API value they
  came from: an API value reads one version, however the consumer moves on.
- Iteration uses `iter.Seq`; sets and maps iterate in Hollow's bucket order.
- Names that collide (with Go keywords, with each other after export-casing,
  or with the handles' own methods `Ordinal`, `API` and `TypeAPI`) get a
  trailing underscore; `codegen.NamesOf` lists every generated name.

## 4) Read/query with the generated API

```go
f, err := os.Open(filepath.Join(blobDir, fmt.Sprintf("snapshot-%d", version1)))
if err != nil {
	log.Fatal(err)
}
engine, err := read.ReadSnapshot(f)
f.Close()
if err != nil {
	log.Fatal(err)
}

movies := movieapi.NewMovieAPI(engine)
for movie := range movies.AllMovieRecord() {
	title, _ := movie.Title()
	year, ok := movie.ReleaseYear()
	if !ok {
		continue // null
	}
	log.Printf("%s (%d)", title, year)
}

// Indexes are created over a binding; api.Static binds to one read state
// (package github.com/shadow-technologies/hollow-native/go/api).
pk, err := movieapi.NewMovieRecordPrimaryKeyIndex(api.Static(movies))
if err != nil {
	log.Fatal(err)
}
movie, ok := pk.Find(int64(2))
if !ok {
	log.Fatal("movie not found")
}
title, _ := movie.Title()
log.Printf("found movie: %s", title)
```

## 5) Publish the next state

```go
version2, err := publish(moviesV2)
if err != nil {
	log.Fatal(err)
}
```

Each cycle adds the full current dataset. Snapshot/delta/reverse-delta emission
is handled by the producer.

## 6) Keep a consumer and indexes fresh

```go
// A local blob store in front of the remote one (Java's withLocalBlobStore).
retriever := consumer.FilesystemRetriever{
	Root:     cacheDir,
	Fallback: remoteBlobRetriever, // your consumer.BlobRetriever (S3, HTTP, ...)
}
// Watches the announced.version file Java's and Go's filesystem announcers
// write, and refreshes the consumer when it changes.
watcher, err := consumer.NewFilesystemAnnouncementWatcher(blobDir, 0)
if err != nil {
	log.Fatal(err)
}
defer watcher.Close()
c, err := consumer.New(retriever, consumer.WithAnnouncementWatcher(watcher))
if err != nil {
	log.Fatal(err)
}
if err := c.Refresh(context.Background()); err != nil {
	log.Fatal(err)
}

// The generated API bound to the consumer: Java's consumer.getAPI().
movies := movieapi.BindMovieAPI(c)
defer movies.Close()
pk, err := movieapi.NewMovieRecordPrimaryKeyIndex(movies)
if err != nil {
	log.Fatal(err)
}
defer pk.Close()

if err := c.RefreshTo(context.Background(), version2); err != nil {
	log.Fatal(err)
}
movie, ok := pk.Find(int64(4))
if !ok {
	log.Fatal("movie id=4 not found after refresh")
}
title, _ := movie.Title()
log.Printf("found movie: %s", title)

// One request reads one consistent version: take the API once.
current := movies.Current()
log.Printf("%d movies", current.MovieRecordTypeAPI().Count())
```

The binding builds the API of every version the consumer reaches, and keeps
indexes created over it on the same versions: `pk.Find` returns a record of
the API version the key was found in. The generic indexes of package `index`
remain available (`index.NewPrimaryKey(c.Engine(), "MovieRecord")` with
`ListenForDeltaUpdates(c)`).

A hash index finds every record matching a key, and its results can be read
without copying:

```go
byYear, err := index.NewHashIndex(c.Engine(), "MovieRecord", "", "releaseYear")
if err != nil {
	log.Fatal(err)
}
for ordinal := range byYear.FindMatches(int32(1999)).All() {
	_ = ordinal
}
```

Indexes hold ordinals and read keys from the state they were built on;
lookups never lock, and allocate only to encode a non-ASCII string key. An
index that listens to a consumer moves to each new state atomically: a
primary key index applies a delta's removed and added records to a copy of
its table, as Java's does with delta updates enabled, and rebuilds after a
snapshot or a large delta.

Refreshes plan their path as `HollowConsumer` does: the nearest snapshot at
or before the requested version and forward deltas from it, forward deltas
when moving up, reverse deltas when moving down, and a double snapshot when no
delta path exists or it is longer than
`DoubleSnapshotConfig.MaxDeltasBeforeDoubleSnapshot` (32 by default).
`c.Engine()` never locks, and every engine it returns stays valid and
unchanged after later refreshes; `c.HoldVersion` holds a version by number
(Java's version holds).

`FilesystemRetriever` reads Hollow's filesystem layout (`snapshot-<v>`,
`delta-<from>-<to>`, `reversedelta-<from>-<to>`); with a `Fallback` it is
Java's local blob store: blobs missing under `Root` are fetched from the
fallback and kept. A remote store implements `consumer.BlobRetriever`, Java's
`HollowConsumer.BlobRetriever`: three lookups (the snapshot at or before a
version, the delta and the reverse delta that start at a version) and
`OpenBlob`, which opens a blob a lookup returned.

## 7) Restore producer state at startup

```go
latest, err := remoteAnnouncementWatcher.Latest(context.Background())
if err != nil {
	log.Fatal(err)
}
// The nearest snapshot at or before latest, then deltas, as a consumer loads it.
if err := p.Restore(context.Background(), latest, remoteBlobRetriever); err != nil {
	log.Fatal(err)
}
```

Restoring avoids cold-start snapshot-only behavior and lets the next cycle
continue the existing delta chain.

Versions come from a `producer.VersionMinter` (by default Java's
`VersionMinterWithCounter` format); pass `producer.WithVersionMinter(...)` to
manage them externally.

## 8) Incremental production and compaction

An incremental producer is fed changes keyed by primary key instead of the
complete state (Java's `HollowProducer.Incremental`):

```go
inc, err := producer.NewIncremental(publisher, producer.WithAnnouncer(announcer))
if err != nil {
	log.Fatal(err)
}
if err := inc.InitializeDataModelFromStructs(MovieRecord{}); err != nil {
	log.Fatal(err)
}
_, err = inc.RunIncrementalCycle(ctx, func(s *producer.IncrementalWriteState) error {
	if err := s.AddOrModify(MovieRecord{ID: 6, Title: "Heat", ReleaseYear: 1995}); err != nil {
		return err
	}
	return s.DeleteKey(write.RecordKey{Type: "MovieRecord", Key: []any{int64(3)}})
})
```

Records can also be given as `*write.FlatRecord`, built with
`write.NewFlatRecordWriter`. `p.RunCompactionCycle(ctx, write.CompactionConfig{...})`
fills ordinal holes left by removed records, gradually when
`ApproxDeltaBytesPerCycle` is set.

## Infrastructure integration points

To connect Hollow to your environment, implement these interfaces:

- producer side: `producer.Publisher`, `producer.Announcer` (or the
  filesystem ones: `producer.FilesystemPublisher`,
  `producer.FilesystemAnnouncer`)
- consumer side: `consumer.BlobRetriever`, `consumer.AnnouncementWatcher`
  (or the filesystem ones: `consumer.FilesystemRetriever`,
  `consumer.FilesystemAnnouncementWatcher`)

## More

- Documentation site: [`docs/`](https://github.com/shadow-technologies/hollow-native/blob/main/docs/index.md), with
  [About These Docs](https://github.com/shadow-technologies/hollow-native/blob/main/docs/project/about-these-docs.md) on how to build it
- Parity status against Java Hollow: [`docs/compatibility/status.md`](https://github.com/shadow-technologies/hollow-native/blob/main/docs/compatibility/status.md)
- Parity suite (functional and performance, how to run it): [`parity/README.md`](https://github.com/shadow-technologies/hollow-native/blob/main/parity/README.md)
- Contributing: [`CONTRIBUTING.md`](https://github.com/shadow-technologies/hollow-native/blob/main/CONTRIBUTING.md); reporting a
  vulnerability: [`SECURITY.md`](https://github.com/shadow-technologies/hollow-native/blob/main/SECURITY.md); releases and versioning:
  [`RELEASING.md`](https://github.com/shadow-technologies/hollow-native/blob/main/RELEASING.md)

## License

Apache License, Version 2.0; see [LICENSE](LICENSE) and [NOTICE](NOTICE). This
module is a port of [Netflix Hollow](https://github.com/Netflix/hollow), which
is licensed under the same terms; it is not affiliated with or endorsed by
Netflix.
