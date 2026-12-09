# hollow-native Go SDK (Alpha)

The Go implementation is currently in **Alpha**.

- APIs may still evolve.
- Interop coverage is broad, but this is still early lifecycle software.
- Pin a commit/tag for production evaluation.

## Getting Started

This walkthrough uses one model and one dataset through the full lifecycle:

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
	Title       string `hollow:"title"`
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

## 2) Publish a snapshot from the model

```go
publisher := producer.NewInMemoryPublisher()
announcer := &producer.InMemoryAnnouncer{}
p, err := producer.New(
	publisher,
	producer.WithAnnouncer(announcer),
)
if err != nil {
	log.Fatal(err)
}

publish := func(movies []MovieRecord) (int64, error) {
	return p.RunCycle(context.Background(), func(state *producer.CycleState) error {
		for _, movie := range movies {
			if _, err := state.AddStruct(movie); err != nil {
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

`state.AddStruct(movie)` keeps the cycle callback close to `state.add(movie)`
style usage while staying idiomatic in Go.

## 3) Choose your API path

You do **not** always need both a Go struct and a `.hollow` file.

- Struct-first path: use `state.AddStruct(movie)` plus `read`/`index` APIs.
- Generated typed API path: run codegen from either Go structs (single source)
  or a `.hollow` schema file.

Use the generated path when you want typed read wrappers such as
`api.FindMovieRecordByPrimaryKey(...)`.

### Option A (single source): generate typed API directly from Go structs

```bash
go run ./cmd/hollow-codegen --go-source ./internal/models/movie.go --go-type MovieRecord --api-name MovieAPI movieapi > ./internal/movieapi/accessors_gen.go
```

Example `go:generate` in your model file:

```go
//go:generate go run github.com/shadow-technologies/hollow-native/go/cmd/hollow-codegen@latest --go-source ./movie.go --go-type MovieRecord --api-name MovieAPI movieapi > ../movieapi/accessors_gen.go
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
go run ./cmd/hollow-codegen --api-name MovieAPI movieapi ./schemas/movie.hollow > ./internal/movieapi/accessors_gen.go
```

Use explicit `.hollow` schemas when you want stricter schema control or when
your model needs collection/reference layouts that are better expressed in
schema text.

## 4) Read/query with the generated API

```go
snapshot, ok := publisher.Snapshot(version1)
if !ok {
	log.Fatal("snapshot missing")
}
engine, err := read.ReadSnapshot(bytes.NewReader(snapshot))
if err != nil {
	log.Fatal(err)
}

api := movieapi.NewMovieAPI(engine)
movie, ok := api.FindMovieRecordByPrimaryKey(int64(2))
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
retriever := consumer.CachedRetriever{
	Root: "/var/lib/hollow/movie-cache",
	Next: remoteBlobRetriever, // your BlobRetriever impl (S3/HTTP/etc.)
}
c, err := consumer.New(
	retriever,
	consumer.WithAnnouncementWatcher(remoteAnnouncementWatcher), // your watcher impl
)
if err != nil {
	log.Fatal(err)
}
if err := c.Refresh(context.Background()); err != nil {
	log.Fatal(err)
}

pk, err := index.NewPrimaryKey(c.Engine(), "MovieRecord")
if err != nil {
	log.Fatal(err)
}
if err := pk.ListenForDeltaUpdates(c); err != nil {
	log.Fatal(err)
}

if err := c.RefreshTo(context.Background(), version2); err != nil {
	log.Fatal(err)
}
ordinal, ok := pk.Find(int64(4))
if !ok {
	log.Fatal("movie id=4 not found after refresh")
}
_ = ordinal
```

`CachedRetriever` behavior:

- `Root`: local disk cache directory for snapshot/delta files.
- `Next`: fallback retriever used on cache misses; downloaded blobs are saved
  back under `Root`.

Java mapping:

- `Root` is equivalent to consumer local blob store
  (`withLocalBlobStore(localDiskDir)`).
- `Next` is equivalent to the primary remote `BlobRetriever`
  (`withBlobRetriever(blobRetriever)`).

## 7) Restore producer state at startup

```go
latest, err := remoteAnnouncementWatcher.Latest(context.Background())
if err != nil {
	log.Fatal(err)
}
blob, err := remoteBlobRetriever.RetrieveSnapshot(context.Background(), latest)
if err != nil {
	log.Fatal(err)
}
defer blob.Close()

restoredState, err := read.ReadSnapshot(blob)
if err != nil {
	log.Fatal(err)
}
if err := p.RestoreFromReadState(latest, restoredState); err != nil {
	log.Fatal(err)
}
```

Restoring avoids cold-start snapshot-only behavior and lets the next cycle
continue the existing delta chain.

If you need externally managed version numbers, use
`RunCycleVersion(ctx, version, ...)` or `RunSnapshotCycle(ctx, version, ...)`.

## Infrastructure integration points

To connect Hollow to your environment, implement these interfaces:

- producer side: `producer.Publisher`, `producer.Announcer`
- consumer side: `consumer.BlobRetriever`, `consumer.AnnouncementWatcher`

## Current docs

- Compatibility and API status: `../docs/compatibility-matrix.md`
- Release/readiness notes: `../docs/release-readiness.md`
- Java vs Go benchmarking: `../docs/performance-benchmarking.md`
