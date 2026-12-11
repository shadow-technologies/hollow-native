# hollow-native

A native Rust implementation of [Netflix Hollow](https://github.com/Netflix/hollow),
the format for disseminating an in-memory data set from a single producer
to many consumers. It reads and writes the blobs Java Hollow reads and
writes (snapshots, deltas, reverse deltas and headers), so Rust producers
and consumers can be mixed with Java and Go ones.

## Status

**In development, not yet released.** The crate is built in the
[hollow-native repository](https://github.com/shadow-technologies/hollow-native),
alongside a Go implementation, and parts of its API are still being built:
the [crate documentation](https://docs.rs/hollow-native) says, module by
module, what works.

Compatibility with Java Hollow is not claimed by reading code: it is what
the repository's [parity suite](https://github.com/shadow-technologies/hollow-native/blob/main/parity/README.md)
establishes, by running this crate and Java Hollow over the same scenarios
and comparing what each produces and reads. A release is made only when the
suite finds no difference from Java.

Releases follow [semantic versioning](https://semver.org). While the major
version is 0, a minor release may change the API, and a patch release never
does; the data format never changes. Each release's changes are in the
[changelog](https://github.com/shadow-technologies/hollow-native/blob/main/rust/CHANGELOG.md),
and the policy is in
[RELEASING.md](https://github.com/shadow-technologies/hollow-native/blob/main/RELEASING.md).

## Requirements

Rust 1.85 or later (edition 2024). At run time the library uses nothing but
the standard library, and it contains no `unsafe` code.

## Example

Load a snapshot and read a field of every record, here the title of every
`Movie` (a reference to a `String` record):

```rust
use std::fs::File;
use std::io::BufReader;

use hollow_native::read::{Column, Ordinal, ReadState};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = "blobs/snapshot-1";
    let state = ReadState::read_snapshot(BufReader::new(File::open(path)?))?;
    let movies = state.object_type("Movie").ok_or("no movies")?;
    let strings = state.object_type("String").ok_or("no strings")?;
    let title: Column<Ordinal> = Column::new(movies, "title")?;
    let text: Column<str> = Column::new(strings, "value")?;
    for ordinal in movies.populated_ordinals() {
        if let Some(title) = title.get(ordinal).and_then(|t| text.get(t)) {
            println!("{title}");
        }
    }
    Ok(())
}
```

The [`examples`](https://github.com/shadow-technologies/hollow-native/tree/main/rust/hollow-native/examples)
directory has more: producing a data set, following a delta chain,
indexes, filters, and the typed layer.

## Documentation

- [API documentation](https://docs.rs/hollow-native) on docs.rs, with the
  Java counterpart of each part of the API.
- The [documentation site](https://github.com/shadow-technologies/hollow-native/blob/main/docs/index.md)
  of the repository: Hollow's concepts, shared by every implementation, and
  how compatibility with Java Hollow is established.

## License

Licensed under the
[Apache License, Version 2.0](https://github.com/shadow-technologies/hollow-native/blob/main/LICENSE).
This crate is a derivative work of Netflix Hollow (Copyright Netflix, Inc.,
Apache License 2.0): its
[NOTICE](https://github.com/shadow-technologies/hollow-native/blob/main/NOTICE)
file, which the crate carries, has the attribution. It is not affiliated with or
endorsed by Netflix.
