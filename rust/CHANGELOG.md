# Changelog

All notable changes to the Rust crates `hollow-native` and
`hollow-native-derive` are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the crates use
[semantic versioning](https://semver.org/spec/v2.0.0.html) with tags of the
form `rust/vX.Y.Z`. While the major version is 0, a minor release may change
the API; a patch release never does. The release policy is in
[RELEASING.md](https://github.com/shadow-technologies/hollow-native/blob/main/RELEASING.md).

## [Unreleased]

The Rust implementation is under construction and has not been released.

### Added

- `schema`: the data model of Hollow types (`Schema`, `ObjectSchema`,
  `ListSchema`, `SetSchema`, `MapSchema`, `Field`, `FieldType`,
  `SchemaKind`), valid by construction (`SchemaError`); the schema language
  (`Schema::parse`, `parse_all`, `Display` as Java's `HollowSchema.toString`,
  `ParseError` with line and column); the binary form inside blobs
  (`Schema::read_binary`, `Schema::write_binary`); and the common and union
  of two object schemas (`ObjectSchema::common`, `ObjectSchema::union`).
- `blob`: the blob header (`BlobHeader::read_from`, `BlobHeader::write_to`,
  `HEADER_VERSION`), `DecodeError`, blob kinds and file names (`BlobKind`,
  `local_name`, `local_path`), compression hooks (`Compressor`,
  `CompressWriter`, `NoCompression`) and the announcement file
  (`ANNOUNCEMENT_FILE`, `read_announcement`, `write_announcement`).
- `read`, `index`, `consumer`: the consumer-side API, as a draft for review:
  every item is declared and documented, and the functions that do the work
  panic with `todo!()` until they are implemented. The examples under
  `hollow-native/examples` show its use.
- `write`, `producer`, `model`, `codegen`: the producer side and the typed
  layer, as a draft for review in the same form: the write state with
  per-thread writers and by-position records, incremental mutations, the
  producer and incremental producer with listeners and Java's validators,
  the traits `#[derive(Hollow)]` implements and the runtime it calls
  (schemas, object mapper, typed handles, typed indexes, a consumer
  attachment), and the schema-to-struct generator. The examples
  `derive_movie.rs` and `derive_mapped.rs` write out the derive's expansion.

### Changed

- `blob::Blob` (moved from `consumer`, which re-exports it) identifies a
  blob for producers and consumers alike, header blobs included; its
  `Display` is the filesystem name, and `Blob::local_path` and
  `Blob::from_local_name` replace `blob::local_name` and `blob::local_path`.
- `blob::Compressor` takes and returns boxed streams it owns, `Send`, so
  that compressed streams can cross threads; `CompressWriter` is `Send`.
