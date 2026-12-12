# Walkthrough

This page follows the life of a Hollow data set in Go, one step at a time: a
producer publishes it, a consumer loads it and reads it through a generated
API, the producer publishes changes, the consumer follows them, and a
restarted producer continues where the last one stopped. After it you know
how the core pieces fit together and which package each one lives in.
{ .hn-lead }

[Install and first run](get-started.md) has the same pieces as one runnable
program. Every Go sample on this page is code that `go test` compiles and
runs, and the output shown is what it printed.

## The pieces

A *producer* runs a *cycle* for each new *state* of the data set, *publishes*
the files consumers need, called *blobs*, to a *blob store*, and *announces*
the new *version*. A *consumer* loads a *snapshot*, the blob holding a
complete state, and from then on follows *deltas*, the blobs holding the
changes between two adjacent states.
[Producers and consumers](../concepts/producers-and-consumers.md) and
[States, snapshots and deltas](../concepts/states-and-deltas.md) explain these
terms in full.

The Go packages that matter on this page:

| Package | Role | Java counterpart |
| --- | --- | --- |
| [`producer`][producer] | Runs cycles, publishes and announces | `HollowProducer` |
| [`consumer`][consumer] | Loads and follows published states | `HollowConsumer` |
| [`codegen`][codegen], `hollow-codegen` | Generates a typed API for a data model | `HollowAPIGenerator` |
| [`api`][api] | Runtime of generated APIs: bindings and typed indexes | `HollowAPI`, `UniqueKeyIndex` |

Import them from the module `github.com/shadow-technologies/hollow-native/go`;
[Install and first run](get-started.md#add-the-module) shows how to add it.

## Producing a data snapshot

A data model can be declared as Go structs. Each struct becomes a Hollow
*type*, each exported field a *field* of it, and the `hollow` struct tag names
the field and marks the fields of the type's *primary key*, the fields that
identify a record. As with Java's object mapper, a `string` field becomes by
default a reference to a shared `String` type, which stores each distinct
string once; the `inline` option stores it in the record instead, which suits
titles and names that rarely repeat. [Model your data](model-data.md) has the
full mapping.

```go
type Movie struct {
	ID          int64   `hollow:"id,key"`
	Title       string  `hollow:"title,inline"`
	ReleaseYear int32   `hollow:"releaseYear"`
	Actors      []Actor `hollow:"actors,set"`
}

// Actor is referenced by Movie.
type Actor struct {
	ActorID   int64  `hollow:"actorId,key"`
	ActorName string `hollow:"actorName,inline"`
}
```

The `Actors` field is used later on this page, in
[Hierarchical data models](#hierarchical-data-models); until then it is left
empty. The first data set has three movies:

```go
var movies = []Movie{
	{ID: 1, Title: "The Matrix", ReleaseYear: 1999},
	{ID: 2, Title: "Beasts of No Nation", ReleaseYear: 2015},
	{ID: 3, Title: "Pulp Fiction", ReleaseYear: 1994},
}
```

A producer needs a [`producer.Publisher`][producer.Publisher], which writes
blobs to the blob store, and usually a
[`producer.Announcer`][producer.Announcer], which makes a published version
known to consumers. The filesystem implementations write the same directory
layout as Java's `HollowFilesystemPublisher` and `HollowFilesystemAnnouncer`,
so a Java consumer can read what this producer writes:

```go
func newProducer(publishDir string) (*producer.Producer, error) {
	publisher, err := producer.NewFilesystemPublisher(publishDir)
	if err != nil {
		return nil, err
	}
	announcer, err := producer.NewFilesystemAnnouncer(publishDir)
	if err != nil {
		return nil, err
	}
	return producer.New(publisher, producer.WithAnnouncer(announcer))
}
```

[`Producer.RunCycle`][producer.Producer.RunCycle] runs one cycle. Its
callback adds the complete data set to a
[`producer.WriteState`][producer.WriteState]; `state.Add` adds a struct and
everything it references:

```go
func publishMovies(ctx context.Context, p *producer.Producer, movies []Movie) (int64, error) {
	return p.RunCycle(ctx, func(state *producer.WriteState) error {
		for _, movie := range movies {
			if _, err := state.Add(movie); err != nil {
				return err
			}
		}
		return nil
	})
}
```

`RunCycle` returns the version it published. After the first cycle the
directory holds a snapshot, a header blob and the announcement:

```text
announced.version
header-20261209161515001
snapshot-20261209161515001
```

!!! note "Publishing to remote storage"
    Writing to a local directory is the easiest way to start. In production
    the blobs usually go to a shared store such as S3, and consumers on other
    machines read them from there. [Run in production](production.md)
    shows how to connect the producer and consumer to any store.

## Generating a consumer API

Consumers usually read the data through an API generated for the data model:
a Go type per Hollow type, with a getter per field. The generator,
`hollow-codegen`, reads the data model as Hollow schema text, the format
Java's `HollowSchemaParser` reads. When the model is declared as Go structs,
[`write.StructSchemas`][write.StructSchemas] gives the schemas the producer
uses, and `String` renders each one as schema text:

```go
func writeSchemaFile(path string) error {
	schemas, err := write.StructSchemas(Movie{})
	if err != nil {
		return err
	}
	var text strings.Builder
	for i, s := range schemas {
		if i > 0 {
			text.WriteString("\n")
		}
		text.WriteString(s.String())
		text.WriteString("\n")
	}
	return os.WriteFile(path, []byte(text.String()), 0o644)
}
```

For the `Movie` struct this writes:

```text title="movie.hollow"
Actor @PrimaryKey(actorId) {
	long actorId;
	string actorName;
}

SetOfActor Set<Actor> @HashKey(actorId);

Movie @PrimaryKey(id) {
	long id;
	string title;
	int releaseYear;
	SetOfActor actors;
}
```

Generate the API from it into a package of your module, here `movieapi`:

```bash
go run github.com/shadow-technologies/hollow-native/go/cmd/hollow-codegen \
    --api-name MovieAPI -o movieapi/api_gen.go movieapi movie.hollow
```

A `go:generate` directive keeps the command next to the code; the examples
of this site use this one, in the directory that holds `movie.hollow`:

```go
//go:generate go run ../../cmd/hollow-codegen --api-name MovieAPI -o movieapi/api_gen.go movieapi movie.hollow
```

!!! note "Generating from Go structs"
    `hollow-codegen` also accepts a Go file (`--go-source`, with `--go-type`
    to select structs). It type-checks the file's package and maps the
    structs with the producer's own mapping (the implementation behind
    `write.StructSchemas`), so the API matches what the producer writes. The
    one restriction: a method such as `HollowTypeName` or `HollowPrimaryKey`
    must be declared in that package and return a constant (or a `[]string`
    literal of constants), because the command reads it without running it.

The generated file is described in
[Read data](read-data.md). In short,
for this model it holds `MovieAPI`, record handles `Movie`, `Actor` and
`SetOfActor` with a getter per field, and a typed primary key index for each
type that declares a primary key.

## Consuming a data snapshot

A consumer needs a [`consumer.BlobRetriever`][consumer.BlobRetriever], which
finds and reads blobs, and usually a
[`consumer.AnnouncementWatcher`][consumer.AnnouncementWatcher], which reports
the announced version. [`consumer.FilesystemRetriever`][consumer.FilesystemRetriever]
and [`consumer.NewFilesystemAnnouncementWatcher`][consumer.NewFilesystemAnnouncementWatcher]
read the directory the producer above writes:

```go
retriever := consumer.FilesystemRetriever{Root: publishDir}
watcher, err := consumer.NewFilesystemAnnouncementWatcher(publishDir, 0)
if err != nil {
	return "", err
}
defer watcher.Close()

c, err := consumer.New(retriever, consumer.WithAnnouncementWatcher(watcher))
if err != nil {
	return "", err
}
movieAPI := movieapi.BindMovieAPI(c)
defer movieAPI.Close()

if err := c.Refresh(ctx); err != nil {
	return "", err
}
printMovies(w, movieAPI.Current())
```

[`Consumer.Refresh`][consumer.Consumer.Refresh] loads the announced version.
`BindMovieAPI` binds the generated API to the consumer: from then on,
`movieAPI.Current()` returns an API value that reads the version the consumer
last reached. An API value reads one version for as long as it is used, so a
request that takes `Current()` once sees a consistent data set even if the
consumer moves on meanwhile.

`printMovies` iterates over every `Movie` record:

```go
func printMovies(w io.Writer, movieAPI *movieapi.MovieAPI) {
	for movie := range movieAPI.AllMovie() {
		id, _ := movie.ID()
		title, _ := movie.Title()
		year, _ := movie.ReleaseYear()
		fmt.Fprintf(w, "%d, %s, %d\n", id, title, year)
	}
}
```

Getters return the value and whether the field is set: the second result is
`false` when the field is null. It prints:

```text title="Output"
1, The Matrix, 1999
2, Beasts of No Nation, 2015
3, Pulp Fiction, 1994
```

!!! note "Integrating with your infrastructure"
    The producer needs a `Publisher` and an `Announcer`; the consumer needs a
    `BlobRetriever` and an `AnnouncementWatcher`. These four interfaces are
    all Hollow needs from your environment, and the consumer-side ones mirror
    the producer-side ones. [Blob store and announcements](../concepts/blob-store.md)
    describes each of them.

## Producing a delta

Later the data set has changed: movie 3 is gone and movies 4 and 5 are new.

```go
var updatedMovies = []Movie{
	{ID: 1, Title: "The Matrix", ReleaseYear: 1999},
	{ID: 2, Title: "Beasts of No Nation", ReleaseYear: 2015},
	{ID: 4, Title: "Goodfellas", ReleaseYear: 1990},
	{ID: 5, Title: "Inception", ReleaseYear: 2010},
}
```

The same producer runs another cycle with the complete new data set; the
code is `publishMovies` again. There is no need to work out what was added,
removed or changed: the producer compares the new state with the previous
one. For every state after the first it publishes a *delta*, which takes a
consumer from the previous state to the new one, and a *reverse delta*,
which takes it back. It also publishes a snapshot of the new state, for
consumers that start later.

!!! note "Producer cycles"
    Each cycle adds every record of the data set, taken from your source of
    truth. A record that is not added again is removed from the new state.

## Consuming a delta

A consumer created with an announcement watcher follows the producer by
itself: the filesystem watcher checks the announcement every second (the
second argument of `NewFilesystemAnnouncementWatcher` sets the interval) and
refreshes the consumer when the version changes. The refresh applies the
delta, and the next call to `movieAPI.Current()` returns the new version. To
move a consumer at once, call `Refresh` yourself; this is what the example
does before printing again:

```text title="Output"
1, The Matrix, 1999
2, Beasts of No Nation, 2015
4, Goodfellas, 1990
5, Inception, 2010
```

!!! hint "Reading during a refresh"
    Reads never wait for a refresh, and a refresh never changes data that a
    reader holds. [`Consumer.Engine`][consumer.Consumer.Engine] and
    `Current()` return the state the consumer has reached; a state once
    returned stays valid and unchanged after the consumer moves on.

States connected by a single delta are *adjacent*, and a sequence of
adjacent states is a *delta chain*.

### Incremental production

When the source of truth reports what changed instead of the whole data set,
an incremental producer saves the work of adding every record each cycle. It
is created like a producer, with
[`producer.NewIncremental`][producer.NewIncremental], and its cycle callback
names the changed records by primary key:

```go
func publishChanges(ctx context.Context, inc *producer.Incremental, changed []Movie, removedIDs []int64) (int64, error) {
	return inc.RunIncrementalCycle(ctx, func(state *producer.IncrementalWriteState) error {
		for _, movie := range changed {
			if err := state.AddOrModify(movie); err != nil {
				return err
			}
		}
		for _, id := range removedIDs {
			key := write.RecordKey{Type: "Movie", Key: []any{id}}
			if err := state.DeleteKey(key); err != nil {
				return err
			}
		}
		return nil
	})
}
```

`AddOrModify` adds a record or replaces the record with the same primary key;
`DeleteKey` removes the record with a key. Every type changed this way must
declare a primary key. Consumers cannot tell an incremental producer from a
full one: starting from the first data set, a cycle that adds movies 4 and 5
and removes movie 3 publishes the same state as the full cycle above.

## Indexing data for retrieval

Most consumers look records up by key rather than iterating over all of
them. The generated API has a primary key index for each type that declares
a primary key:

```go
idx, err := movieapi.NewMoviePrimaryKeyIndex(movieAPI)
if err != nil {
	return "", err
}
defer idx.Close()

if movie, ok := idx.Find(2); ok {
	title, _ := movie.Title()
	fmt.Fprintln(w, "Found movie:", title)
}
```

```text title="Output"
Found movie: Beasts of No Nation
```

An index created over a binding follows the consumer: after each refresh it
answers for the new version, and the record it returns belongs to the API
version it found the key in.

!!! hint "Create indexes once"
    Building an index costs time proportional to the number of records;
    a lookup costs a hash and a few comparisons, takes no lock and allocates
    nothing. Create the indexes a service needs when it starts and share them
    between requests.

[Index and query](index-and-query.md) covers unique keys over other
fields, compound keys and hash indexes.

## Hierarchical data models

A record can reference other records. Here each movie references a set of
actors:

```go
var moviesWithActors = []Movie{
	{ID: 1, Title: "The Matrix", ReleaseYear: 1999, Actors: []Actor{
		{ActorID: 101, ActorName: "Keanu Reeves"},
		{ActorID: 102, ActorName: "Laurence Fishburne"},
		{ActorID: 103, ActorName: "Carrie-Anne Moss"},
		{ActorID: 104, ActorName: "Hugo Weaving"},
	}},
	{ID: 6, Title: "Event Horizon", ReleaseYear: 1997, Actors: []Actor{
		{ActorID: 102, ActorName: "Laurence Fishburne"},
		{ActorID: 105, ActorName: "Sam Neill"},
	}},
}
```

`state.Add(movie)` adds the movie, its set of actors and each actor, so the
data model has the types `Movie`, `SetOfActor` and `Actor`.

!!! hint "Deduplication"
    Laurence Fishburne appears in both movies, but the state holds one
    `Actor` record for him, referenced by both sets: identical records are
    stored once. The state above has five `Actor` records, not six.

Actors can be looked up by their primary key the same way as movies:

```go
actorIdx, err := movieapi.NewActorPrimaryKeyIndex(movieAPI)
if err != nil {
	return "", err
}
defer actorIdx.Close()

if actor, ok := actorIdx.Find(102); ok {
	name, _ := actor.ActorName()
	fmt.Fprintln(w, "Found actor:", name)
}
fmt.Fprintln(w, "Actor records:", movieAPI.Current().ActorTypeAPI().Count())
```

```text title="Output"
Found actor: Laurence Fishburne
Actor records: 5
```

## Restoring at startup

A producer is redeployed from time to time. A new producer knows nothing of
the state its predecessor published, so its first cycle can only publish a
snapshot. Consumers that already hold a state would then have to load that
snapshot next to their current state, a
[double snapshot](../concepts/memory-and-sharding.md#double-snapshots), which temporarily
doubles their memory.

To avoid that, a new producer *restores* the last announced state before its
first cycle; the first cycle then publishes a delta from it.
[`Producer.Restore`][producer.Producer.Restore] is Java's
`HollowProducer.restore(version, blobRetriever)`: it loads the version through
a consumer of the blob store and continues the chain from it, and fails if
the store does not reach that version. A state you already hold, such as a
consumer's `Engine()`, can be restored with `Producer.RestoreState` instead;
the consumer's state is not modified by the producer and stays usable. It
must be the whole published state: the state of a consumer that reads with a
type filter is refused.

```go
func restore(ctx context.Context, p *producer.Producer, retriever consumer.BlobRetriever, watcher consumer.AnnouncementWatcher) error {
	latest, err := watcher.Latest(ctx)
	if err != nil {
		return err
	}
	if latest == consumer.NoAnnouncementAvailable {
		return nil // nothing was published yet: the first cycle starts a delta chain
	}
	// Restore loads the announced state the way a consumer does: from the
	// nearest snapshot, following deltas if that version has no snapshot of
	// its own.
	return p.Restore(ctx, latest, retriever)
}
```

At startup, create the producer, initialize its data model, and restore.
Initialize the data model first, so that the producer knows the types it will
write and can carry each restored type over to them, even when the data model
changed between deployments:

```go
func startProducer(ctx context.Context, publishDir string) (*producer.Producer, error) {
	p, err := newProducer(publishDir)
	if err != nil {
		return nil, err
	}
	if err := p.InitializeDataModelFromStructs(Movie{}); err != nil {
		return nil, err
	}
	watcher, err := consumer.NewFilesystemAnnouncementWatcher(publishDir, 0)
	if err != nil {
		return nil, err
	}
	defer watcher.Close()
	retriever := consumer.FilesystemRetriever{Root: publishDir}
	if err := restore(ctx, p, retriever, watcher); err != nil {
		return nil, err
	}
	return p, nil
}
```

After the restore, the first cycle publishes a delta from the restored
version, and consumers follow it like any other.
