# Tools

This page covers what the Rust crate offers for looking into a Hollow data
set: printing records, changes over time, comparing two states, checksums
and memory use, and where the command-line tools stand. After it you can
inspect what a producer published or a consumer holds, from Rust code.
{ .hn-lead }

Java Hollow ships a larger toolset, including web UIs, and the Go
implementation ports a set of tools and command-line programs. The Rust
crate has none of these as library modules or programs yet: it has the
generic read API they are built on, and the few lines each needs are on
this page. For each Java tool, the table gives the Rust counterpart, or
what to use instead; [Not ported](../compatibility/not-ported.md#rust) lists
the rest.

<div class="hn-mapping" markdown>

| Java tool | Rust |
| --- | --- |
| `HollowMetricsCollector` | `producer::MetricsCollector` ([Produce](produce.md#metrics)), `consumer::MetricsCollector` ([Consume](consume.md#metrics)) |
| `HollowFilesystemBlobStorageCleaner` | Not ported; see [Cleaning the blob store](production.md#cleaning-the-blob-store) |
| Hollow Explorer UI, `HollowRecordStringifier`, `HollowRecordJsonStringifier` | Not ported; see [Printing records](#printing-records) |
| History UI, `HollowHistory` | Not ported; see [Changes over time](#changes-over-time) |
| `HollowDiff`, diff UI | Not ported; see [Comparing two states](#comparing-two-states) |
| Heap usage analysis | Indexes only; see [Memory use](#memory-use) |
| Usage tracking (`HollowSamplingDirector`) | Not ported |
| `TransitiveSetTraverser` | Not ported; follow references with the generic API ([Following references](#following-references)) |
| `HollowFilterConfig`, `TypeFilter` | [`TypeFilter`][hollow_native::read::TypeFilter] ([Filtering](consume.md#filtering)) |
| `HollowCombiner`, `HollowSplitter` | Not ported |
| `HollowStateDeltaPatcher` | Not ported |
| `HollowChecksum` | [`ReadState::checksum`][hollow_native::read::ReadState::checksum] ([Checksums](#checksums)) |
| `HollowFieldMatchQuery`, index lookups | [Scanning](index-and-query.md#scanning), the [indexes](index-and-query.md) |

</div>

## Printing records

The generic read API reads any record without the data model's types. This
function prints a record of any object type, field by field, with the
schema the state holds:

```rust
/// Prints a record of any object type, field by field, without knowing the
/// data model.
fn print_record(
    out: &mut impl Write,
    state: &ReadState,
    type_name: &str,
    ordinal: Ordinal,
) -> Result<(), Box<dyn Error>> {
    let objects = state.object_type(type_name).ok_or("no such object type")?;
    let record = objects.record(ordinal).ok_or("no record at this ordinal")?;
    writeln!(out, "{type_name} {ordinal}:")?;
    for (position, field) in objects.schema().fields().iter().enumerate() {
        let value = match record.read_value(position) {
            None => "null".to_owned(),
            Some(FieldValue::String(s)) => format!("{:?}", s.to_string()),
            Some(FieldValue::Ref(target)) => match field.field_type() {
                FieldType::Reference(to) => format!("-> {to} {target}"),
                _ => format!("-> {target}"),
            },
            Some(other) => format!("{other:?}"),
        };
        writeln!(out, "  {}: {value}", field.name())?;
    }
    Ok(())
}
```

```text title="Output"
Movie 0:
  id: Long(1)
  title: "The Matrix"
  releaseYear: Int(1999)
  actors: -> SetOfActor 0
```

A list, set or map record is printed the same way from its record view
(`list_type`, `set_type`, `map_type`, then `record(ordinal)` and `iter`).
The crate's example `dump` (`rust/hollow-native/examples/dump.rs`) writes
every record of every type of a state as text, without knowing the data
model; it is what the Rust parity driver's `dump` command writes:

```bash
cargo run --example dump -- BLOBS snapshot:1 delta:1-2 reversedelta:2-1
```

A state's types, at a glance:

```rust
/// The schemas of a state, as text: what a state holds, at a glance.
fn print_schemas(out: &mut impl Write, state: &ReadState) -> std::io::Result<()> {
    for type_state in state.types() {
        let schema: &Schema = type_state.schema();
        let records = type_state.populated_ordinals().len();
        writeln!(out, "{} ({records} records)", schema.name())?;
    }
    Ok(())
}
```

```text title="Output"
Actor (1 records)
Movie (3 records)
SetOfActor (2 records)
```

A record as JSON (Java's `HollowRecordJsonStringifier`) has no counterpart:
read the record into its Rust type with `read_owned` and serialize that
with the serializer you use.

## Changes over time

[`ReadState::changes_since`][hollow_native::read::ReadState::changes_since]
gives the records removed and added between two states of one delta chain,
type by type, computed from the deltas: [Version holds](consume.md#version-holds)
prints it for two bundles. Java's `HollowHistory`, which keeps a browsable
history of every version, is not ported; keep the bundles (or the
`changes_since` results) a tool needs.

## Comparing two states

Java's `HollowDiff` compares two states by primary key, field by field, in
any data model. It is not ported. For a typed model, a comparison by key is
a few lines over typed views and primary key indexes
([Indexes and queries](../concepts/indexes.md)); this one reports the movies
removed, added and changed between two states, which need not be on one
delta chain:

```rust
/// The ids of the movies removed, added and changed between two states.
fn diff_movies(
    out: &mut impl Write,
    older: &ReadState,
    newer: &ReadState,
) -> Result<(), Box<dyn Error>> {
    let model = Model::<Movie>::new()?;
    let (old, new): (View<Movie>, View<Movie>) = (model.bind(older), model.bind(newer));
    let new_by_id = UniqueKeyIndex::primary_key(newer, "Movie")?;
    let old_by_id = UniqueKeyIndex::primary_key(older, "Movie")?;
    for movie in old.all() {
        let id = movie.id().ok_or("a movie without an id")?;
        match new_by_id.find(id).and_then(|ordinal| new.get(ordinal)) {
            None => writeln!(out, "removed: {id}")?,
            Some(now) if now.read_owned()? != movie.read_owned()? => {
                writeln!(out, "changed: {id}")?
            }
            Some(_) => {}
        }
    }
    for movie in new.all() {
        let id = movie.id().ok_or("a movie without an id")?;
        if old_by_id.find(id).is_none() {
            writeln!(out, "added: {id}")?;
        }
    }
    Ok(())
}
```

```text title="Output"
changed: 2
removed: 3
added: 4
```

Owned values compare with `==` (`Movie` derives `PartialEq`); comparing
handles' getters instead avoids allocating. Between two states of one delta
chain, `changes_since` finds the changed ordinals without scanning.

## Memory use

Indexes report their size:
[`UniqueKeyIndex::approx_heap_size`][hollow_native::index::UniqueKeyIndex::approx_heap_size]
and [`HashIndex::approx_heap_size`][hollow_native::index::HashIndex::approx_heap_size]:

```rust
fn print_index_sizes(out: &mut impl Write, state: &ReadState) -> Result<(), Box<dyn Error>> {
    let by_id = UniqueKeyIndex::primary_key(state, "Movie")?;
    writeln!(
        out,
        "primary key index of Movie: {} bytes",
        by_id.approx_heap_size()
    )?;
    Ok(())
}
```

```text title="Output"
primary key index of Movie: 24 bytes
```

A state does not report its heap size, and Java's heap usage analysis has
no counterpart. Measure the process: its resident size, and the system
allocator's own statistics. [Measured performance](../compatibility/performance.md#rust)
gives the retained heap of the comparison's states, and
[The memory allocator](production.md#the-memory-allocator) how glibc's
settings change a consumer's resident size.

## Following references

Java's `TransitiveSetTraverser` collects the records that records
reference, or are referenced by, transitively. It is not ported. References
are ordinals ([`ObjectState::read_ref`][hollow_native::read::ObjectState],
the element ordinals of list, set and map records, and each type's schema
names the type a reference leads to), so a traversal is a walk over the
generic API, as `print_record` above follows a field to `SetOfActor 0`.

## Checksums

[`ReadState::checksum`][hollow_native::read::ReadState::checksum] computes
Java's `HollowChecksum` of a state, and
[`checksum_with_common_schemas`][hollow_native::read::ReadState::checksum_with_common_schemas]
the checksum over the types and fields two states share, which stays
comparable across a data model change (Java's
`forStateEngineWithCommonSchemas`). The checksum covers every record at
its ordinal, so two states with different checksums differ; the parity
suite compares them with Java's, and the producer's integrity check uses
them:

```rust
fn print_checksums(
    out: &mut impl Write,
    older: &ReadState,
    newer: &ReadState,
) -> std::io::Result<()> {
    writeln!(out, "checksum: {:08x}", newer.checksum() as u32)?;
    // Over the schemas both states share: comparable across a data model change.
    let common = newer.checksum_with_common_schemas(older) as u32;
    writeln!(out, "checksum over the common schemas: {common:08x}")
}
```

!!! differs "Differs from Java"
    `checksum_with_common_schemas` leaves out a type of another kind in
    each state, a list, set or map type whose schema differs (element,
    key or value type, hash key), and an object field of another type (a
    reference to another type), where Java throws.

```text title="Output"
checksum: 910f8339
checksum over the common schemas: 910f8339
```

## Command-line tools

The Go implementation ships `hollow-codegen`, `hollow-query`,
`hollow-checksum`, `hollow-diff` and `hollow-history`; the Rust crate ships
no command-line tool yet, and they are planned after its first release. Until
then:

| Go tool | In Rust |
| --- | --- |
| `hollow-codegen` | [`codegen::generate`][hollow_native::codegen::generate] from a build script ([Read data](read-data.md#structs-generated-from-schemas)) |
| `hollow-query` | the [indexes](index-and-query.md) and a [scan](index-and-query.md#scanning) in a small program |
| `hollow-checksum` | `ReadState::checksum` ([Checksums](#checksums)) |
| `hollow-diff`, `hollow-history` | [Comparing two states](#comparing-two-states), [Changes over time](#changes-over-time) |

The Go tools read any blob store in Hollow's filesystem layout, whichever
implementation wrote it, so they work on data a Rust producer published.
