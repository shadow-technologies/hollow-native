# Use the state engines

The producer and the consumer are built on two lower-level pieces: a *write
state*, which holds the records of the state being produced and writes
blobs, and a *read state*, which a snapshot loads and a delta moves to the
next version. This page uses them directly, as you would without a producer
or consumer: for tests, tools, or a pipeline that manages blobs its own way.
After it you can write and read snapshots, deltas and reverse deltas by
hand, refuse a delta that does not apply, and work with the ordinals of two
states.
{ .hn-lead }

The blobs these states write and read are described in
[States, snapshots and deltas](../concepts/states-and-deltas.md) and, byte
by byte, in the [Blob format](../reference/blob-format.md).

## State engines

<div class="hn-mapping" markdown>

| | Java | Rust |
| --- | --- | --- |
| Write state engine | `HollowWriteStateEngine`, `HollowBlobWriter` | [`write::WriteState`][hollow_native::write::WriteState] |
| Read state engine | `HollowReadStateEngine`, `HollowBlobReader` | [`read::ReadState`][hollow_native::read::ReadState] |
| From a producer | `getWriteEngine()`, `getReadState()` | `Producer::write_state()`, `Producer::read_state()` |
| From a consumer | `getStateEngine()` | `consumer.current().state()` |

</div>

The read side differs from Java's in one important way. A Java read state
engine is a single mutable object that a delta updates in place. A
`ReadState` is immutable: [`apply_delta`][hollow_native::read::ReadState::apply_delta]
returns a new state, built for the types and shards the delta changes, which
shares every other type with the state it was applied to (through `Arc`).
The state it was called on never changes, and keeps reading its version
from any number of threads, without locks, for as long as it is held;
cloning one is cheap. This is what lets a consumer hand out bundles without
a refresh lock.

The write side takes `&self` to add records, so that any number of threads
add at once ([Add records](add-records.md#adding-from-several-threads)),
and `&mut self` for everything that must not overlap an add: writing
blobs, `prepare_for_next_cycle`, `reset_to_last_prepare_for_next_cycle`,
restoring, applying mutations and compacting. The compiler therefore
refuses a program in which a write could overlap an add.

## Ordinals

Each record of a state has an [ordinal](../concepts/records-and-ordinals.md#ordinals),
an integer that identifies it within its type and locates its data; the
write state assigns them. A type state's `populated_ordinals()` is the set
of ordinals that hold a record, and its reads take an ordinal and a field
position. This function prints the title of every movie with its ordinal:

```rust
fn print_populated_ordinals(out: &mut impl Write, state: &ReadState) -> std::io::Result<()> {
    let Some(movies) = state.object_type("Movie") else {
        return Ok(());
    };
    let Some(title) = movies.field_index("title") else {
        return Ok(());
    };
    for ordinal in movies.populated_ordinals() {
        if let Some(text) = movies.read_str(ordinal, title) {
            writeln!(out, "{ordinal} {text}")?;
        }
    }
    Ok(())
}
```

!!! differs "No ghost records"
    In Java, a record a delta removed stays readable at its ordinal until the
    next delta (a *ghost record*), so that readers in flight see consistent
    data. Here a removed ordinal reads as absent in the new state, and
    readers in flight keep consistent data because they hold the previous
    state, which still has the record
    ([Reading a removed record](../concepts/records-and-ordinals.md#reading-a-removed-record)).

## Writing and reading a snapshot, a delta and a reverse delta

A cycle on a write state adds the complete data set, writes the blobs of the
new state, and `prepare_for_next_cycle` makes it the previous state of the
next cycle. The first cycle writes a snapshot; each later one writes a
delta from the previous state and a reverse delta back (and a snapshot when
one is wanted). [`ReadState::read_snapshot`][hollow_native::read::ReadState::read_snapshot]
loads a snapshot, and `apply_delta` applies a delta or a reverse delta:

```rust
fn state_engines(out: &mut impl Write) -> Result<(), Box<dyn Error>> {
    let mut state = WriteState::new();
    add_movies(
        &state,
        &[
            (1, "The Matrix"),
            (2, "Beasts of No Nation"),
            (3, "Pulp Fiction"),
        ],
    )?;
    let mut snapshot = Vec::new();
    state.write_snapshot(&mut snapshot)?;

    let first = ReadState::read_snapshot(&snapshot[..])?;
    print_populated_ordinals(out, &first)?;

    // The next cycle: the complete data set again. The write state works
    // out the delta, and the reverse delta back.
    state.prepare_for_next_cycle();
    add_movies(
        &state,
        &[
            (1, "The Matrix"),
            (2, "Beasts of No Nation"),
            (4, "Goodfellas"),
            (5, "Inception"),
        ],
    )?;
    let (mut delta, mut reverse_delta) = (Vec::new(), Vec::new());
    state.write_delta(&mut delta)?;
    state.write_reverse_delta(&mut reverse_delta)?;
    state.prepare_for_next_cycle();

    let second = first.apply_delta(&delta[..])?;
    print_populated_ordinals(out, &second)?;

    // A delta applies only to the state it was computed from.
    match second.apply_delta(&delta[..]) {
        Err(read::Error::DeltaMismatch { .. }) => {
            writeln!(out, "delta refused: the state is not at the delta's origin")?;
        }
        other => return Err(format!("unexpected: {other:?}").into()),
    }
    // The reverse delta takes it back.
    let back = second.apply_delta(&reverse_delta[..])?;
    print_populated_ordinals(out, &back)?;

    // Every blob starts with a header that names the states it leads from
    // and to.
    let header = BlobHeader::read_from(&delta[..])?;
    assert_eq!(header.origin_randomized_tag, first.randomized_tag());
    assert_eq!(header.destination_randomized_tag, second.randomized_tag());
    Ok(())
}
```

```text title="Output"
0 The Matrix
1 Beasts of No Nation
2 Pulp Fiction
0 The Matrix
1 Beasts of No Nation
3 Goodfellas
4 Inception
delta refused: the state is not at the delta's origin
0 The Matrix
1 Beasts of No Nation
2 Pulp Fiction
```

Pulp Fiction's ordinal 2 is a hole after the delta; it is not reused in the
cycle that removed the record, so that no ordinal is removed and added by
the same delta. Blobs are read from any `std::io::Read`: a file (through a
`BufReader`), a network stream, or bytes in memory.

A delta can only be applied to the state it was computed from: each state
carries a random tag, and a delta's [`BlobHeader`][hollow_native::blob::BlobHeader]
names the tag of its origin. Otherwise `apply_delta` returns
[`read::Error::DeltaMismatch`][hollow_native::read::Error::DeltaMismatch]. A
truncated or corrupt blob is a [`read::Error::Decode`][hollow_native::read::Error::Decode],
never a panic. The whole delta is read and checked before anything is
built, so after any error nothing was built and the state is as it was.
`reset_to_last_prepare_for_next_cycle` discards what a cycle of the write
state added, as a producer does when a cycle fails.

`write_header` writes a state's header blob alone (its tags and schemas),
and `set_header_tag` adds a tag to the next blobs, which
`ReadState::header_tags` reads back.

## Indexes over a state

The generic indexes of the module [`index`][hollow_native::index] work on
any `ReadState`, including one read by hand as above;
[Generic indexes](index-and-query.md#generic-indexes) shows them, and
[Keeping an index up to date](index-and-query.md#keeping-an-index-up-to-date)
how `updated` follows a state to the next.

## Comparing populated ordinals

A validator or listener of the cycle that produced a state sees the
previous state too, and can compare the two to find what the cycle removed
and added. When the state continues a delta chain, it is the previous state
with the cycle's delta applied, so
[`changes_since`][hollow_native::read::ReadState::changes_since] gives the
records removed and added, from the delta (Java's `getPreviousOrdinals`
compared with `getPopulatedOrdinals`):

```rust
/// Counts the records of a type that the cycle which produced `produced`
/// removed. Call it from a validator or a listener of that cycle.
fn removed_records(produced: &ProducedState<'_>, type_name: &str) -> usize {
    let Some((_, previous)) = produced.previous else {
        return 0; // the first state of a delta chain
    };
    produced
        .state
        .changes_since(previous)
        .and_then(|changes| changes.get(type_name).map(|t| t.removed().len()))
        .unwrap_or(0)
}
```

From the first to the second state of the [Walkthrough](walkthrough.md#producing-a-delta):

```text title="Output"
movies removed by the last cycle: 1
```

A consumer gives the same information between any two versions it held
([Version holds](consume.md#version-holds)). To compare the populated
ordinals of two states directly, each type state's `populated_ordinals()`
is an [`OrdinalSet`][hollow_native::read::OrdinalSet] with `contains`,
`len` and an iterator.

## Delta-based input

A producer normally re-adds the whole data set every cycle. When the source
of truth delivers changes instead, use the
[incremental producer](produce.md#the-incremental-producer), which carries
the previous state over, removes the records a cycle names together with
whatever only they referenced, and adds the new ones.

The same operations exist on a write state for code that manages cycles
itself: `add_all_objects_from_previous_cycle`, `add_ordinal_from_previous_cycle`
and `remove_ordinal_from_this_cycle` (Java's methods of the same names),
and [`apply_mutations`][hollow_native::write::WriteState::apply_mutations],
which applies a [`Mutations`][hollow_native::write::Mutations] keyed by
primary key the way the incremental producer does. `restore_from` carries
a read state over into a write state, so that its next cycle writes a delta
from it, which is what a producer's restore does.
