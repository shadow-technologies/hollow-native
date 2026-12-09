# Hollow Format Inventory

This inventory records the Java format rules that Go code must match. It is a
living checklist for implementation and test coverage.

## Schema encoding

Reference: `third_party/hollow-java/hollow/src/main/java/com/netflix/hollow/core/schema`.

- The first schema byte is a kind id: object `0`, set `1`, list `2`, map `3`,
  keyed set `4`, keyed map `5`, keyed object `6`.
- Schema names and field/type names are serialized with Java
  `DataOutput.writeUTF`, which is modified UTF-8 prefixed by a two-byte length.
- Object schemas optionally encode primary key field paths, then a two-byte field
  count, then name/type/reference triples.
- List schemas encode an element type.
- Set schemas encode an element type and optional hash key field paths.
- Map schemas encode key and value types and optional hash key field paths.

## Variable-length integers

Reference: `core/memory/encoding/VarInt.java`.

- Hollow VarInt is big-endian base-128 with the high bit as continuation.
- The single byte `0x80` is reserved as a null marker in nullable contexts.
- Negative `int` values encode to five bytes; negative `long` values encode to
  ten bytes with an initial `0x81` sign/continuation byte.

## Blob envelope

Reference: `core/HollowBlobHeader.java`,
`core/read/engine/HollowBlobHeaderReader.java`, and
`core/write/HollowBlobHeaderWriter.java`.

- Blob headers begin with format version `1030`.
- Headers carry origin and destination randomized tags used to validate deltas.
- The historical envelope contains schema lists and forward-compatible skip
  regions.
- Header tags are encoded as Java UTF key/value pairs.
- Optional parts use version `1031`.

## Type payloads

Reference: `core/read/engine/{object,list,set,map}` and matching write paths.

- Each type block carries a schema, shard metadata, and one or more shard
  payloads.
- Snapshot payloads include max ordinals and populated ordinal bit sets.
- Delta payloads include gap-encoded removal and addition ordinal streams.
- Multi-shard data uses power-of-two shard counts and interleaves global
  ordinals by shard.

## Checksums

Reference: `tools/checksum/HollowChecksum.java` and
`core/memory/encoding/HashCodes.java`.

- Checksums are behavioral verification data, not blob framing.
- Type checksums are sorted by type name before being merged into a total.
- Object checksum field order is sorted by common field name.
- Set and map checksums intentionally reflect physical hash bucket ordering.
