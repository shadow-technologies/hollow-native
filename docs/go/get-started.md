# Install and first run

This page adds the Go module to a project and runs a producer and a consumer
in one program, in a few minutes, so that you can see what Hollow does before
reading how. After it you can add the module, read what a producer leaves in
its blob store, and know which four interfaces connect Hollow to real
storage.
{ .hn-lead }

If you prefer to understand the pieces first, read
[What Hollow is](../concepts/index.md) and the [Walkthrough](walkthrough.md),
and come back. The module ships no cloud integration: the program below uses
a local directory, and [Plugging in infrastructure](#plugging-in-infrastructure)
explains how to replace it with the storage you use.

## Add the module

The Go implementation needs Go 1.23 or later (the oldest Go version its
code needs) and has no dependencies outside the standard library. Its module is `github.com/shadow-technologies/hollow-native/go`,
with versions tagged `go/vX.Y.Z` in the repository:

```bash
go get github.com/shadow-technologies/hollow-native/go@latest
```

The implementation is in alpha, at version 0: its API may change in a minor
release (v0.1 to v0.2), never in a patch release, and the changelog
(`go/CHANGELOG.md`) says what changed and what to do. `go get` records the
version in your `go.mod`; read the changelog before moving to a new minor
version. The release policy is in `RELEASING.md` at the repository root.

## Run the demo

The demo is `go/internal/docsite/quickstart` in the repository. From the
`go` directory of a clone:

```bash
go run ./internal/docsite/quickstart
```

It creates a directory under the system's temporary directory, runs three
producer cycles one second apart, and has a consumer follow them:

```text
publishing to /tmp/hollow-quickstart-3754183631
producer: cycle 1 published 3 movies
consumer: loaded a snapshot, 3 movies
producer: cycle 2 published 4 movies
consumer: applied a delta, 4 movies
producer: cycle 3 published 4 movies
consumer: applied a delta, 4 movies
```

The consumer loaded the first version from a *snapshot*, then followed each
change with a *delta* ([States, snapshots and deltas](../concepts/states-and-deltas.md)
explains both). The directory now holds what the producer published:

```bash
ls -1 /tmp/hollow-quickstart-3754183631
```

```text
announced.version
delta-20261209161515001-20261209161515002
delta-20261209161515002-20261209161516003
header-20261209161515001
header-20261209161515002
header-20261209161516003
reversedelta-20261209161515002-20261209161515001
reversedelta-20261209161516003-20261209161515002
snapshot-20261209161515001
snapshot-20261209161515002
snapshot-20261209161516003
```

The numbers are versions: by default the UTC time of the cycle followed by a
counter, as Java's producer mints them. For each version there is a
*snapshot* (the complete data set), a *header* (its schemas and metadata),
and, from the second version on, a *delta* from the previous version and a
*reverse delta* back to it. `announced.version` holds the latest version. The
layout is the one Java's filesystem publisher writes, so a Java consumer can
read this directory, and the Go consumer can read one Java wrote.

## What the program does

The data model is a Go struct. The `hollow` tag names each field, `key`
marks the primary key, and `inline` stores the title in the record rather
than as a reference to a shared `String` record (the default for strings, as
in Java):

```go
type Movie struct {
	ID          int64  `hollow:"id,key"`
	Title       string `hollow:"title,inline"`
	ReleaseYear int32  `hollow:"releaseYear"`
}
```

The producer publishes to the directory and announces each version there:

```go
// The producer writes blobs and the announcement to dir.
publisher, err := producer.NewFilesystemPublisher(dir)
if err != nil {
	return err
}
announcer, err := producer.NewFilesystemAnnouncer(dir)
if err != nil {
	return err
}
p, err := producer.New(publisher, producer.WithAnnouncer(announcer))
if err != nil {
	return err
}
```

The consumer reads from the same directory. Its announcement watcher checks
the announced version every `interval` and refreshes the consumer when it
changes; the refresh listener (`printer`, below) prints each update:

```go
// The consumer reads blobs from dir and checks the announcement every
// interval; refreshed receives each version it reaches.
watcher, err := consumer.NewFilesystemAnnouncementWatcher(dir, interval)
if err != nil {
	return err
}
defer watcher.Close()
refreshed := make(chan int64, 16)
c, err := consumer.New(consumer.FilesystemRetriever{Root: dir},
	consumer.WithAnnouncementWatcher(watcher),
	consumer.WithRefreshListener(&printer{out: out, refreshed: refreshed}))
if err != nil {
	return err
}
```

Each cycle adds the complete data set. The producer works out what changed
since the previous cycle and publishes the delta:

```go
version, err := p.RunCycle(ctx, func(state *producer.WriteState) error {
	for _, movie := range movies {
		if _, err := state.Add(movie); err != nil {
			return err
		}
	}
	return nil
})
if err != nil {
	return err
}
fmt.Fprintf(out, "producer: cycle %d published %d movies\n", cycle, len(movies))
if cycle == 1 {
	// Load the first version now; the watcher takes it from here.
	if err := c.Refresh(ctx); err != nil {
		return err
	}
}
// Wait until the consumer has followed the announcement.
for v := range refreshed {
	if v == version {
		break
	}
}
```

The listener embeds [`consumer.BaseRefreshListener`][consumer.BaseRefreshListener],
which implements every event as a no-op, and overrides the events it needs.
It reads the number of `Movie` records straight from the
[`read.Engine`][read.Engine] the consumer reached:

```go
// printer is a consumer.RefreshListener that reports every refresh.
type printer struct {
	consumer.BaseRefreshListener
	out       io.Writer
	refreshed chan<- int64
}

func (l *printer) SnapshotUpdateOccurred(version int64, engine read.Engine) {
	fmt.Fprintf(l.out, "consumer: loaded a snapshot, %d movies\n", countMovies(engine))
}

func (l *printer) DeltaUpdateOccurred(version int64, engine read.Engine) {
	fmt.Fprintf(l.out, "consumer: applied a delta, %d movies\n", countMovies(engine))
}

func (l *printer) RefreshSuccessful(_, afterVersion, _ int64) {
	select {
	case l.refreshed <- afterVersion:
	default: // nobody is waiting
	}
}

func countMovies(engine read.Engine) int {
	movies, ok := engine.Type("Movie")
	if !ok {
		return 0
	}
	return movies.Object.PopulatedCount()
}
```

A real service reads records through a generated API and indexes rather than
through the engine; the [Walkthrough](walkthrough.md) shows both. In a
real deployment the producer and the consumers also run in separate
processes, usually on separate machines; they only share the blob store and
the announcement.

## Plugging in infrastructure

The demo publishes to and reads from a local directory. To distribute data to
other machines, the producer and the consumer are given implementations of
four small interfaces instead:

| Side | Interface | The demo uses |
| --- | --- | --- |
| Producer | [`producer.Publisher`][producer.Publisher] | `producer.NewFilesystemPublisher` |
| Producer | [`producer.Announcer`][producer.Announcer] | `producer.NewFilesystemAnnouncer` |
| Consumer | [`consumer.BlobRetriever`][consumer.BlobRetriever] | `consumer.FilesystemRetriever` |
| Consumer | [`consumer.AnnouncementWatcher`][consumer.AnnouncementWatcher] | `consumer.NewFilesystemAnnouncementWatcher` |

[Blob store and announcements](../concepts/blob-store.md) describes what each
must do, and [Run in production](production.md) implements all four over a
generic object store, the shape of S3, GCS or Azure Blob Storage. Swapping
them in changes only the construction code above.

!!! note "Shared filesystems"
    The filesystem implementations can also serve a filesystem that several
    machines mount. The publisher writes each blob under a temporary name and
    renames it into place, so a consumer of the same filesystem never reads a
    partial blob.

## Plug in your data model

To use your own data, replace `Movie` with your structs and add them in the
cycle. [Model your data](model-data.md) explains how Go types map to Hollow
types, and [Add records](add-records.md) how records are added. Then
continue with the [Walkthrough](walkthrough.md), which adds a generated
API, indexes and restoring a producer after a restart.
