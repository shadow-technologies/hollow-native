# Use the state engines

The producer and the consumer are built on two lower-level pieces: a *write
state engine*, which holds the records of the state being produced and writes
blobs, and a *read state engine*, which loads blobs and holds a state for
reading. This page uses them directly, as you would without a producer or
consumer: for tests, tools, or a pipeline that manages blobs its own way.
After it you can write and read snapshots, deltas and reverse deltas by hand,
and work with the ordinals of two states.
{ .hn-lead }

The blobs these engines write and read are described in
[States, snapshots and deltas](../concepts/states-and-deltas.md) and, byte
by byte, in the [Blob format](../reference/blob-format.md).

## State engines

<div class="hn-mapping" markdown>

| | Java | Go |
| --- | --- | --- |
| Write state engine | `HollowWriteStateEngine` | [`write.Engine`][write.Engine] |
| Read state engine | `HollowReadStateEngine` | [`read.Engine`][read.Engine] |
| From a producer | `getWriteEngine()` | `Producer.WriteEngine()` |
| From a consumer | `getStateEngine()` | `Consumer.Engine()` |

</div>

The two engines differ from Java's in one important way. A Java read state
engine is a single mutable object that a delta updates in place. A Go
`read.Engine` is a small value whose type states are immutable: applying a
delta builds new states for the types it changes and keeps the others, so a
copy of the engine taken before the delta keeps reading the old state. This is
what lets a consumer hand out states without locks.

## Ordinals

Each record of a state has an [ordinal](../concepts/records-and-ordinals.md#ordinals),
an integer that identifies it within its type and locates its data; the
write engine assigns them. A type state's `Ordinals` iterates over its
populated ordinals, and its read methods take an ordinal and a field name.
This function prints the title of every movie with its ordinal:

```go
func printPopulatedOrdinals(w io.Writer, engine read.Engine) {
	movies, ok := engine.Type("Movie")
	if !ok {
		return
	}
	for ordinal := range movies.Object.Ordinals() {
		title, _ := movies.Object.ReadString(ordinal, "title")
		fmt.Fprintln(w, ordinal, title)
	}
}
```

!!! differs "No ghost records"
    In Java, a record a delta removed stays readable at its ordinal until the
    next delta (a *ghost record*), so that readers in flight see consistent
    data. In Go a removed ordinal reads as absent in the new state, and
    readers in flight keep consistent data because they hold the previous
    state, which still has the record
    ([Reading a removed record](../concepts/records-and-ordinals.md#reading-a-removed-record)).

## Writing a snapshot

A write engine is created with [`write.New`][write.New]. Records are added to
it, here with [`write.AddStruct`][write.AddStruct], the function behind the
producer's `state.Add`; types are registered as the structs that map to them
are first added. `WriteSnapshot` writes the state as a snapshot blob:

```go
func writeSnapshot(w io.Writer, writeEngine *write.Engine, movies []Movie) error {
	for _, movie := range movies {
		if _, err := write.AddStruct(writeEngine, movie); err != nil {
			return err
		}
	}
	return writeEngine.WriteSnapshot(w)
}
```

Adding records is safe from several goroutines at once; writing blobs and
everything else that concerns the whole cycle is not, and must wait until
every add has returned.

## Reading a snapshot

[`read.ReadSnapshot`][read.ReadSnapshot] loads a snapshot into a new engine,
which the generated API, or the engine's own type states, can read. The
function below reads the snapshot written above, then applies the delta and
reverse delta of the next section:

```go
func readSnapshotAndDeltas(w io.Writer, snapshot, delta, reverseDelta []byte) error {
	readEngine, err := read.ReadSnapshot(bytes.NewReader(snapshot))
	if err != nil {
		return err
	}
	printPopulatedOrdinals(w, readEngine)
```

```text title="Output"
0 The Matrix
1 Beasts of No Nation
2 Pulp Fiction
```

A blob is validated as it is read: a corrupt blob is an error wrapping
`read.ErrCorrupt`, and a truncated one an error wrapping
`io.ErrUnexpectedEOF`.

## Writing a delta

The same write engine produces the next state. `PrepareForNextCycle` ends the
cycle whose blobs were written: its state becomes the *previous* state, and
the engine accepts the next cycle's records. The complete new data set is
added again; the engine works out what changed. `WriteDelta` writes the delta
from the previous state to the new one, and `WriteReverseDelta` the delta back:

```go
func writeDelta(delta, reverseDelta io.Writer, writeEngine *write.Engine, movies []Movie) error {
	writeEngine.PrepareForNextCycle()
	for _, movie := range movies {
		if _, err := write.AddStruct(writeEngine, movie); err != nil {
			return err
		}
	}
	if err := writeEngine.WriteDelta(delta); err != nil {
		return err
	}
	return writeEngine.WriteReverseDelta(reverseDelta)
}
```

Once a cycle has written a blob, the engine refuses new records until
`PrepareForNextCycle` is called. `ResetToLastPrepareForNextCycle` discards a
cycle's records instead, which is how the producer rolls back a failed cycle.

## Reading a delta

`ApplyDelta` moves a read engine to the state a delta leads to:

```go
if err := readEngine.ApplyDelta(bytes.NewReader(delta)); err != nil {
	return err
}
printPopulatedOrdinals(w, readEngine)
```

```text title="Output"
0 The Matrix
1 Beasts of No Nation
3 Goodfellas
4 Inception
```

Pulp Fiction's ordinal 2 is now a hole; it is not reused in the cycle that
removed the record, so that no ordinal is removed and added by the same delta.

A delta can only be applied to the state it was computed from: each state
carries a random tag, and a delta names the tag of its origin. Otherwise
`ApplyDelta` returns an error wrapping
[`read.ErrDeltaMismatch`][read.ErrDeltaMismatch]. A delta is read and
validated in full before the engine changes, so after any error the engine
is unchanged:

```go
// Applying the delta again fails, and leaves the engine as it was.
err = readEngine.ApplyDelta(bytes.NewReader(delta))
if errors.Is(err, read.ErrDeltaMismatch) {
	fmt.Fprintln(w, "delta refused: the engine is not at the delta's origin")
}
// The reverse delta takes it back.
if err := readEngine.ApplyDelta(bytes.NewReader(reverseDelta)); err != nil {
	return err
}
printPopulatedOrdinals(w, readEngine)
```

```text title="Output"
delta refused: the engine is not at the delta's origin
0 The Matrix
1 Beasts of No Nation
2 Pulp Fiction
```

!!! danger "One goroutine applies deltas"
    `ApplyDelta` changes the `read.Engine` value it is called on, and must
    not run concurrently with other uses of that same value. Copies of the
    value taken before are safe to read from any goroutine. The consumer
    takes care of this for you.

## Indexes over an engine

The generic indexes of package [`index`][index] work on any `read.Engine`,
including one read by hand as above; [Generic indexes](index-and-query.md#generic-indexes)
shows them.

## Comparing populated ordinals

The ordinals a type holds in a state are its populated ordinals (see
[Ordinals](#ordinals)). A validator or listener of the cycle
that produced a state can also see the ordinals of the previous state, and
compare the two to find what the cycle removed and added. Both are bit sets,
`[]uint64` with bit `o%64` of word `o/64` set for ordinal `o`, and must not be
modified:

```go
// removedRecords counts the records of a type that the cycle which produced
// state removed. Call it from a validator or a listener of that cycle.
func removedRecords(state *producer.ReadState, typeName string) int {
	current := state.PopulatedOrdinals(typeName)
	removed := 0
	for ordinal := range read.PopulatedOrdinals(state.PreviousOrdinals(typeName)) {
		word, bit := int(ordinal/64), uint(ordinal%64)
		if word >= len(current) || current[word]&(1<<bit) == 0 {
			removed++
		}
	}
	return removed
}
```

From the first to the second state of the [Walkthrough](walkthrough.md#producing-a-delta):

```text title="Output"
movies removed by the last cycle: 1
```

A consumer's [version holds](consume.md#version-holds) give
the same information between any two held versions, as `read.OrdinalSet` values.

## Delta-based input

A producer normally re-adds the whole data set every cycle. When the source
of truth delivers changes instead, use the
[incremental producer](produce.md#the-incremental-producer), which
carries the previous state over, removes the records a cycle names together
with whatever only they referenced, and adds the new ones.

The same operations exist on a write engine for code that manages cycles
itself: `AddAllObjectsFromPreviousCycle`, `RemoveOrdinalFromThisCycle`, and
`ApplyMutations`, which applies a set of changes keyed by primary key
(`write.Mutations`) the way the incremental producer does.
