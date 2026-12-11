# hollow-native-derive

`#[derive(Hollow)]` for [`hollow-native`](https://crates.io/crates/hollow-native),
a native Rust implementation of [Netflix Hollow](https://github.com/Netflix/hollow).

## Status

**In development, not yet released.** It is built in the
[hollow-native repository](https://github.com/shadow-technologies/hollow-native)
and released with `hollow-native` as a pair, with the same version: the
code the macro generates calls the library's runtime, and the library
requires exactly the derive of its own release.

## Use

Do not depend on this crate directly: enable the `derive` feature of
`hollow-native`, which re-exports the macro.

```toml
[dependencies]
hollow-native = { version = "0.1", features = ["derive"] }
```

(from the first release on).

With `use hollow_native::Hollow;`:

```rust
#[derive(Hollow)]
struct Movie {
    #[hollow(key)]
    id: i64,
    #[hollow(inline)]
    title: String,
    release_year: i32,
}
```

The struct then maps to the Hollow type
`Movie @PrimaryKey(id) { long id; string title; int releaseYear; }`, with
Java's object-mapper rules: values are added with `Writer::add`, and read in
place through the generated handle `MovieRef<'a>` (`movie.title()`,
`movie.release_year()`) or back into a `Movie`.

The [crate documentation](https://docs.rs/hollow-native-derive) lists the
`#[hollow(...)]` options, the errors, and what the macro generates; the
mapping itself, with runnable examples, is documented in the `model` module
of [`hollow-native`](https://docs.rs/hollow-native/latest/hollow_native/model/).
For a data model that exists only as schemas, `hollow_native::codegen`
generates the annotated structs.

## Requirements

Rust 1.85 or later (edition 2024). The macro depends on `syn`, `quote` and
`proc-macro2` only, and contains no `unsafe` code.

## License

Licensed under the
[Apache License, Version 2.0](https://github.com/shadow-technologies/hollow-native/blob/main/LICENSE).
This crate is part of hollow-native, a derivative work of Netflix Hollow
(Copyright Netflix, Inc., Apache License 2.0): its
[NOTICE](https://github.com/shadow-technologies/hollow-native/blob/main/NOTICE)
file, which the crate carries, has the attribution. It is not affiliated with or
endorsed by Netflix.
