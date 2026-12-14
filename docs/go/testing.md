# Test

This page shows how to test Go code that reads Hollow data: building a state
from structs in a unit test, running a real producer and consumer in a test,
and replaying a published [delta chain](../concepts/states-and-deltas.md#delta-chains).
After it you can cover indexes, listeners and readers with fast,
deterministic tests.
{ .hn-lead }

Package [`hollowtest`][hollowtest] is the Go counterpart of Java's
`hollow-test` artifact: it builds read states, producers and consumers over
blobs kept in memory, from the structs of the data model.

<div class="hn-mapping" markdown>

| Java `hollow-test` | Go |
| --- | --- |
| `HollowReadStateEngineBuilder` | [`hollowtest.ReadEngine`][hollowtest.ReadEngine]: [a state from structs](#a-state-from-structs) |
| `StateEngineRoundTripper` | [`hollowtest.RoundTrip`][hollowtest.RoundTrip] |
| `TestHollowConsumer`, `TestBlobRetriever`, `TestAnnouncementWatcher` | [`hollowtest.Producer`][hollowtest.Producer] and its `NewConsumer`: [a producer and a consumer](#a-producer-and-a-consumer-in-a-test) |
| `HollowTestDataAPIGenerator` | Not ported: test data is written as structs |

</div>

## A state from structs

A function that reads through the generated API only needs a
[`read.Engine`][read.Engine]. [`hollowtest.ReadEngine`][hollowtest.ReadEngine]
builds one from structs: it adds them to a write engine, writes a snapshot
in memory and reads it back. Here it tests `countMoviesFrom` from
[Read data](read-data.md#the-type-api):

```go
func TestCountMoviesFrom(t *testing.T) {
	engine, err := hollowtest.ReadEngine(
		Movie{ID: 1, Title: "The Matrix", ReleaseYear: 1999},
		Movie{ID: 2, Title: "Fight Club", ReleaseYear: 1999},
		Movie{ID: 3, Title: "Inception", ReleaseYear: 2010},
	)
	if err != nil {
		t.Fatal(err)
	}
	if got := countMoviesFrom(movieapi.NewMovieAPI(engine), 1999); got != 2 {
		t.Errorf("countMoviesFrom(1999) = %d, want 2", got)
	}
}
```

The records go through the same encoding a consumer reads, so what the test
sees is what production would see. They can be of several top-level types;
each is registered when its first value is added. A test that populated a
write engine itself reads it back with
[`hollowtest.RoundTrip`][hollowtest.RoundTrip].

## A producer and a consumer in a test

Code that follows a consumer, such as indexes, bindings and refresh
listeners, is best tested with a real consumer.
[`hollowtest.NewProducer`][hollowtest.NewProducer] returns a producer that
publishes into memory: each `Publish` runs a real producer cycle and returns
the version it published, and `NewConsumer` returns a consumer of those
versions. [`hollowtest.Records`][hollowtest.Records] passes a slice of
structs as a data set:

```go
func TestIndexFollowsDeltas(t *testing.T) {
	ctx := context.Background()
	p, err := hollowtest.NewProducer()
	if err != nil {
		t.Fatal(err)
	}
	v1, err := p.Publish(ctx, hollowtest.Records(movies)...)
	if err != nil {
		t.Fatal(err)
	}
	v2, err := p.Publish(ctx, hollowtest.Records(updatedMovies)...)
	if err != nil {
		t.Fatal(err)
	}
	c, err := p.NewConsumer()
	if err != nil {
		t.Fatal(err)
	}
	if err := c.RefreshTo(ctx, v1); err != nil {
		t.Fatal(err)
	}
	movieAPI := movieapi.BindMovieAPI(c)
	defer movieAPI.Close()
	idx, err := movieapi.NewMoviePrimaryKeyIndex(movieAPI)
	if err != nil {
		t.Fatal(err)
	}
	defer idx.Close()

	if err := c.RefreshTo(ctx, v2); err != nil {
		t.Fatal(err)
	}
	if _, ok := idx.Find(3); ok {
		t.Error("movie 3 was removed, but the index still finds it")
	}
	if _, ok := idx.Find(5); !ok {
		t.Error("movie 5 was added, but the index does not find it")
	}
}
```

The consumer moves only when the test calls `RefreshTo`, or `Refresh` for
the latest version published, which makes the test deterministic. The
producer takes the options of [`producer.New`][producer.New] (validators,
listeners), and its `Producer` method returns the underlying producer for
incremental or compaction cycles. The blobs are those a producer publishes
in production, deltas between versions included.

## Replaying a delta chain

A published chain, copied from production or produced by a test, can be
replayed to check how code behaves at every version. This function loads the
oldest snapshot in a directory and follows the deltas from there, never
loading a second snapshot:

```go
// followChain loads the oldest snapshot in dir and follows its deltas to the
// end of the chain, never loading a second snapshot, and calls visit at
// every version.
func followChain(ctx context.Context, dir string, visit func(version int64, engine read.Engine) error) error {
	retriever := consumer.FilesystemRetriever{Root: dir}
	c, err := consumer.New(retriever, consumer.WithDoubleSnapshotConfig(consumer.DoubleSnapshotConfig{
		AllowDoubleSnapshot:           false,
		MaxDeltasBeforeDoubleSnapshot: math.MaxInt,
	}))
	if err != nil {
		return err
	}
	snapshots, err := filepath.Glob(filepath.Join(dir, "snapshot-*"))
	if err != nil || len(snapshots) == 0 {
		return fmt.Errorf("no snapshot in %s", dir)
	}
	var versions []int64
	for _, s := range snapshots {
		if v, err := strconv.ParseInt(strings.TrimPrefix(filepath.Base(s), "snapshot-"), 10, 64); err == nil {
			versions = append(versions, v)
		}
	}
	next := slices.Min(versions)
	for {
		if err := c.RefreshTo(ctx, next); err != nil {
			return err
		}
		if err := visit(c.Version(), c.Engine()); err != nil {
			return err
		}
		delta, ok, err := retriever.DeltaBlob(ctx, c.Version(), consumer.VersionLatest)
		if err != nil || !ok {
			return err
		}
		next = delta.ToVersion
	}
}
```

The retriever's own lookups (`DeltaBlob` here) find the next version, so the
function works on any chain in Hollow's filesystem layout, whichever
implementation produced it.

### The public fake data set

Netflix publishes a fake data set produced by Java Hollow, a catalog of books
with about a hundred deltas and snapshots of about 170 MB, in the S3 bucket
`hollow-oss-public` under `fakedata/`. The repository's script
`tools/java-fixtures/download-fakedata.sh <dir>` downloads it into a
directory in the filesystem layout, without AWS credentials. With
`HOLLOW_FAKEDATA_DIR` set to that directory, `go test ./read -run
TestApplyPublicS3FakeDataChainRoundTrip` replays the chain in Go, and
`go test ./parity -run TestPublicFakeData` compares Go with Java on it.
[Run all three implementations together](../rust/testing.md#the-public-fake-data-set)
to check Go and Rust against the same Java snapshot and delta digests.
The module's other tests do not need the download.
