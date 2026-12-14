# hollow-native

A native Rust implementation of [Netflix Hollow](https://github.com/Netflix/hollow),
the format for distributing an in-memory data set from a single producer to
many consumers. It reads and writes the blobs Java Hollow reads and writes
(snapshots, deltas, reverse deltas and headers), so Rust producers and
consumers can be mixed with Java and Go ones.

## Status

**Not yet released.** The crate is built in the
[hollow-native repository](https://github.com/shadow-technologies/hollow-native),
alongside a Go implementation. It covers the core of Java Hollow: the
producer and the incremental producer, the consumer, the read and write
states, indexes, the object mapper and a typed read API
(`#[derive(Hollow)]`, or structs generated from schema text), the
validators Java ships, filters and checksums.

Compatibility with Java Hollow is not claimed by reading code: it is what
the repository's [parity suite](https://github.com/shadow-technologies/hollow-native/blob/main/parity/README.md)
establishes, by running this crate and Java Hollow over the same scenarios
and comparing what each produces and reads. It finds no difference from
Java Hollow 7.17.0.

How far to trust it: this is new code. It has not yet run in a production
service. It was written with AI assistance (Anthropic's Claude), and no
person has reviewed it line by line. What stands behind it is the parity
suite, and code reviews by separate AI agents whose findings were fixed with
tests. Try it against your own data before you depend on it: a consumer
running next to a Java one, compared by checksum, is a cheap way to do that.

Releases will follow [semantic versioning](https://semver.org). While the
major version is 0, a minor release may change the API, and a patch
release never does; the data format never changes. Each release's changes
are in the [changelog](https://github.com/shadow-technologies/hollow-native/blob/main/rust/CHANGELOG.md),
and the policy is in
[RELEASING.md](https://github.com/shadow-technologies/hollow-native/blob/main/RELEASING.md).

## Requirements

Rust 1.85 or later (edition 2024). At run time the library uses nothing but
the standard library, and it contains no `unsafe` code. The `derive`
feature, off by default, adds `#[derive(Hollow)]` from the crate
`hollow-native-derive`. From the first release on:

```toml
[dependencies]
hollow-native = { version = "0.1", features = ["derive"] }
```

## Example

A data model as a Rust struct, a producer that publishes it to a directory,
and a consumer that loads it with a typed primary key index (the imports
are `hollow_native::Hollow` and items of the modules `consumer`, `model`,
`producer` and `write`):

```rust
#[derive(Hollow)]
struct Movie {
    #[hollow(key)]
    id: i64,
    #[hollow(inline)]
    title: String,
    release_year: i32,
}

fn publish_and_read(dir: &Path) -> Result<(), Box<dyn Error>> {
    // A producer publishes each version of the data set to a blob store,
    // here a directory, and announces it.
    let mut producer = Producer::builder(FilesystemPublisher::new(dir))
        .announcer(FilesystemAnnouncer::new(dir))
        .build()?;
    producer.run_cycle(|cycle| {
        let mut writer = cycle.writer();
        writer.add(&Movie {
            id: 1,
            title: "The Matrix".into(),
            release_year: 1999,
        })?;
        writer.add(&Movie {
            id: 2,
            title: "Inception".into(),
            release_year: 2010,
        })?;
        Ok::<(), write::Error>(())
    })?;

    // A consumer loads the announced version, with a typed primary key
    // index attached: every version it loads carries the index built for it.
    let consumer = Consumer::builder(FilesystemRetriever::new(dir))
        .announcement_watcher(FilesystemAnnouncementWatcher::new(dir))
        .build();
    let by_id = consumer.attach(Model::<Movie>::new()?.primary_key_index());
    consumer.refresh()?;

    // Per request: one consistent version, read in place.
    let bundle = consumer.current();
    if let Some(movie) = bundle.get(&by_id)?.find(2) {
        if let (Some(title), Some(year)) = (movie.title(), movie.release_year()) {
            println!("{title} ({year})"); // Inception (2010)
        }
    }
    Ok(())
}
```

The [`examples`](https://github.com/shadow-technologies/hollow-native/tree/main/rust/hollow-native/examples)
directory has more: producing with validators and several threads, the
incremental producer, following a blob store, delta chains, hash keys,
filters, and data models known only at run time.

## Documentation

- The [documentation site](https://github.com/shadow-technologies/hollow-native/blob/main/docs/rust/index.md)
  of the repository: a guide to this crate (install and first run, a
  walkthrough, modelling, producing, consuming, indexing, validating,
  running in production, testing, migrating from Java), Hollow's concepts,
  and how compatibility with Java Hollow is established.
- The [API documentation](https://docs.rs/hollow-native), with the Java
  counterpart of each part of the API.

## License

Licensed under the
[Apache License, Version 2.0](https://github.com/shadow-technologies/hollow-native/blob/main/LICENSE).
This crate is a derivative work of Netflix Hollow (Copyright Netflix, Inc.,
Apache License 2.0): its
[NOTICE](https://github.com/shadow-technologies/hollow-native/blob/main/NOTICE)
file, which the crate carries, has the attribution. It is not affiliated with or
endorsed by Netflix.
