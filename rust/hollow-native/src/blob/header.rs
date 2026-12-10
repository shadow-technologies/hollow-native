// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;
use std::io::{self, Read, Write};

use super::{DecodeError, HEADER_VERSION};
use crate::encoding::{BlobInput, BlobOutput};
use crate::schema::Schema;

/// How many schemas are allocated for before they are read.
const EAGER_SCHEMAS: usize = 256;

/// The header every snapshot, delta and reverse delta starts with (Java's
/// `HollowBlobHeader`).
///
/// It is written as:
///
/// 1. the format version [`HEADER_VERSION`], a big-endian `i32`;
/// 2. the origin and destination randomized tags, big-endian `i64`s;
/// 3. the schemas, inside an envelope from before Hollow 2.2: a varint byte
///    count (zero if there are no schemas, otherwise their size plus one),
///    the varint schema count, the schemas in their binary form, then a
///    varint count of bytes to skip, where later versions may add data;
/// 4. the header tags: a big-endian `u16` count, then each name and value in
///    Java's modified UTF-8.
///
/// After the header, a snapshot or delta holds the varint number of type
/// states, then the states.
///
/// ```
/// use hollow_native::blob::BlobHeader;
/// use hollow_native::schema::Schema;
///
/// let mut header = BlobHeader::default();
/// header.destination_randomized_tag = 0x1234_5678;
/// header.schemas.push(Schema::parse("Movie { long id; string title; }")?);
/// header.tags.insert("source".into(), "example".into());
///
/// let mut blob = Vec::new();
/// header.write_to(&mut blob)?;
///
/// let read = BlobHeader::read_from(&blob[..])?;
/// assert_eq!(read, header);
/// assert_eq!(read.schemas[0].name(), "Movie");
/// assert_eq!(read.tags["source"], "example");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BlobHeader {
    /// The randomized tag of the state a delta or reverse delta applies to;
    /// a consumer refuses a delta whose origin is not its current state.
    /// Java writes -1 in a snapshot that does not follow a known state.
    pub origin_randomized_tag: i64,
    /// The randomized tag of the state the blob holds or leads to.
    pub destination_randomized_tag: i64,
    /// The schemas of the data model, in the order the producer wrote them.
    pub schemas: Vec<Schema>,
    /// The header tags of the state, which producers use to record metadata
    /// such as the versions of input data. Java keeps them in a hash map;
    /// they are written in name order, so that blobs are reproducible.
    pub tags: BTreeMap<String, String>,
}

impl BlobHeader {
    /// Reads the header at the start of a blob (Java's
    /// `HollowBlobHeaderReader.readHeader`).
    ///
    /// The reader is read through a buffer, so bytes after the header may
    /// be consumed too: this reads a header to inspect it, not as the start
    /// of reading the whole blob.
    ///
    /// It returns [`DecodeError::UnsupportedVersion`] for a blob of another
    /// format version, and another [`DecodeError`] for data that ends early
    /// or does not decode.
    pub fn read_from<R: Read>(reader: R) -> Result<BlobHeader, DecodeError> {
        BlobHeader::decode(&mut BlobInput::new(reader))
    }

    /// Writes the header (Java's `HollowBlobHeaderWriter.writeHeader`).
    ///
    /// It returns an error of kind [`InvalidInput`](io::ErrorKind::InvalidInput)
    /// if there are more than 32767 tags or a tag's name or value is longer
    /// than 65535 bytes of Java's modified UTF-8, which Java cannot read.
    pub fn write_to<W: Write>(&self, writer: W) -> io::Result<()> {
        let mut out = BlobOutput::new(writer);
        self.encode(&mut out)?;
        out.finish().map(drop)
    }

    /// Reads a header from the start of blob data, leaving `input` at the
    /// first byte after it.
    pub(crate) fn decode<R: Read>(input: &mut BlobInput<R>) -> Result<BlobHeader, DecodeError> {
        let version = input.read_i32()?;
        if version != HEADER_VERSION {
            return Err(DecodeError::UnsupportedVersion(version));
        }
        let origin_randomized_tag = input.read_i64()?;
        let destination_randomized_tag = input.read_i64()?;

        // Java only tests the envelope's byte count for zero: the schemas and
        // the skip count that follow say how long they are.
        let mut schemas = Vec::new();
        if input.read_vint()? != 0 {
            let count = input.read_count("negative schema count")?;
            schemas.reserve(count.min(EAGER_SCHEMAS));
            for _ in 0..count {
                schemas.push(Schema::decode(input)?);
            }
            let skip = input.read_count("negative forward-compatibility byte count")?;
            input.skip(skip as u64)?;
        }

        // Java reads the count as a signed short; the writer never writes
        // more than i16::MAX tags.
        let count = input.read_i16()?;
        let count = usize::try_from(count)
            .map_err(|_| DecodeError::Corrupt("negative header tag count"))?;
        let mut tags = BTreeMap::new();
        for _ in 0..count {
            let name = input.read_utf()?;
            let value = input.read_utf()?;
            // As in Java's map, a later tag of the same name wins.
            tags.insert(name, value);
        }
        Ok(BlobHeader {
            origin_randomized_tag,
            destination_randomized_tag,
            schemas,
            tags,
        })
    }

    /// Writes the header to blob data.
    pub(crate) fn encode<W: Write>(&self, out: &mut BlobOutput<W>) -> io::Result<()> {
        let tag_count = i16::try_from(self.tags.len()).map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidInput, "more than 32767 header tags")
        })?;
        let schema_count = i32::try_from(self.schemas.len())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "too many schemas"))?;

        out.write_i32(HEADER_VERSION)?;
        out.write_i64(self.origin_randomized_tag)?;
        out.write_i64(self.destination_randomized_tag)?;

        let mut envelope = BlobOutput::new(Vec::new());
        envelope.write_vint(schema_count)?;
        for schema in &self.schemas {
            schema.encode(&mut envelope)?;
        }
        let envelope = envelope.finish()?;
        // Plus one for the skip count, the "new backwards compatibility
        // envelope" in Java's words.
        let envelope_len = i32::try_from(envelope.len() + 1).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "schemas too large for a header",
            )
        })?;
        out.write_vint(envelope_len)?;
        out.write_bytes(&envelope)?;
        out.write_vint(0)?;

        out.write_u16(tag_count as u16)?;
        for (name, value) in &self.tags {
            out.write_utf(name)?;
            out.write_utf(value)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::generator;
    use crate::test_util::{Rng, flip_bit, proper_prefixes};

    fn sample(rng: &mut Rng) -> BlobHeader {
        let mut header = BlobHeader {
            origin_randomized_tag: rng.next_u64() as i64,
            destination_randomized_tag: rng.next_u64() as i64,
            schemas: Vec::new(),
            tags: BTreeMap::new(),
        };
        let schema_count = rng.index(6);
        header.schemas = generator::data_model(rng, schema_count);
        for i in 0..rng.index(4) {
            header
                .tags
                .insert(format!("tag.{i}"), "välue".repeat(rng.index(3)));
        }
        header
    }

    fn encode(header: &BlobHeader) -> Vec<u8> {
        let mut bytes = Vec::new();
        header.write_to(&mut bytes).unwrap();
        bytes
    }

    #[test]
    fn layout_matches_java() {
        let mut header = BlobHeader {
            origin_randomized_tag: -1,
            destination_randomized_tag: 2,
            ..Default::default()
        };
        header.schemas.push(Schema::parse("L List<E>;").unwrap());
        header.tags.insert("b".into(), "2".into());
        header.tags.insert("a".into(), "1".into());
        let mut want = vec![0, 0, 0x04, 0x06];
        want.extend_from_slice(&(-1i64).to_be_bytes());
        want.extend_from_slice(&2i64.to_be_bytes());
        // Envelope: 1 + count byte + 7 schema bytes, the count, the schema,
        // and nothing to skip.
        want.extend_from_slice(&[9, 1, 0x02, 0, 1, b'L', 0, 1, b'E', 0]);
        // Tags in name order.
        want.extend_from_slice(&[0, 2, 0, 1, b'a', 0, 1, b'1', 0, 1, b'b', 0, 1, b'2']);
        assert_eq!(encode(&header), want);
    }

    /// The header ends where the blob's type states start; the reader must
    /// not take any of their bytes.
    #[test]
    fn decoding_stops_at_end_of_header() {
        let mut rng = Rng::new(8);
        for _ in 0..200 {
            let header = sample(&mut rng);
            let mut bytes = encode(&header);
            bytes.extend_from_slice(&[0x03, 0xab]);
            let mut input = BlobInput::with_buffer_size(&bytes[..], 16);
            assert_eq!(BlobHeader::decode(&mut input).unwrap(), header);
            assert_eq!(input.read_vint().unwrap(), 3);
            assert_eq!(input.read_u8().unwrap(), 0xab);
        }
    }

    /// Readers skip what a later writer adds to the envelope, and an empty
    /// envelope means no schemas.
    #[test]
    fn envelope_is_forward_compatible() {
        let mut bytes = vec![0, 0, 0x04, 0x06];
        bytes.extend_from_slice(&[0; 16]);
        bytes.extend_from_slice(&[12, 1, 0x02, 0, 1, b'L', 0, 1, b'E', 3, 0xaa, 0xbb, 0xcc]);
        bytes.extend_from_slice(&[0, 0]);
        let header = BlobHeader::read_from(&bytes[..]).unwrap();
        assert_eq!(header.schemas, [Schema::parse("L List<E>;").unwrap()]);

        let mut bytes = vec![0, 0, 0x04, 0x06];
        bytes.extend_from_slice(&[0; 16]);
        bytes.extend_from_slice(&[0, 0, 1, 0, 1, b'k', 0, 0]);
        let header = BlobHeader::read_from(&bytes[..]).unwrap();
        assert!(header.schemas.is_empty());
        assert_eq!(header.tags["k"], "");
    }

    #[test]
    fn other_versions_are_refused() {
        let mut bytes = encode(&BlobHeader::default());
        bytes[3] = 0x07;
        assert!(matches!(
            BlobHeader::read_from(&bytes[..]),
            Err(DecodeError::UnsupportedVersion(1031))
        ));
    }

    #[test]
    fn unwritable_tags_are_refused() {
        let mut header = BlobHeader::default();
        header.tags.insert("long".into(), "x".repeat(70_000));
        assert_eq!(
            header.write_to(Vec::new()).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        let mut header = BlobHeader {
            tags: (0..32_768)
                .map(|i| (i.to_string(), String::new()))
                .collect(),
            ..BlobHeader::default()
        };
        assert_eq!(
            header.write_to(Vec::new()).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        header.tags.pop_first();
        let bytes = encode(&header);
        assert_eq!(BlobHeader::read_from(&bytes[..]).unwrap(), header);
    }

    /// Every truncation is an error, and damaged bytes give an error or a
    /// header, never a panic.
    #[test]
    fn damaged_headers_are_refused_or_valid() {
        let mut rng = Rng::new(9);
        for _ in 0..60 {
            let bytes = encode(&sample(&mut rng));
            for prefix in proper_prefixes(&bytes) {
                assert!(
                    matches!(
                        BlobHeader::read_from(prefix),
                        Err(DecodeError::UnexpectedEof)
                    ),
                    "prefix of {} bytes",
                    prefix.len()
                );
            }
            for bit in 0..bytes.len() * 8 {
                if let Ok(header) = BlobHeader::read_from(&flip_bit(&bytes, bit)[..]) {
                    let again = encode(&header);
                    assert_eq!(BlobHeader::read_from(&again[..]).unwrap(), header);
                }
            }
        }
    }

    /// A blob is read by one input from start to end: after the header of
    /// a Java snapshot come the number of type states and the first state,
    /// which starts with its schema.
    #[test]
    fn java_snapshot_continues_after_header() {
        let blob = include_bytes!("../../tests/data/edge-dedup-snapshot-1.blob");
        let mut input = BlobInput::with_buffer_size(&blob[..], 64);
        let header = BlobHeader::decode(&mut input).unwrap();
        assert_eq!(input.read_vint().unwrap(), 3);
        assert_eq!(Schema::decode(&mut input).unwrap(), header.schemas[0]);
    }

    #[test]
    fn huge_counts_fail_at_end_of_data() {
        let mut bytes = vec![0, 0, 0x04, 0x06];
        bytes.extend_from_slice(&[0; 16]);
        bytes.extend_from_slice(&[1, 0x87, 0xff, 0xff, 0xff, 0x7f]);
        bytes.extend_from_slice(&[0x02, 0, 1, b'L', 0, 1, b'E']);
        assert!(matches!(
            BlobHeader::read_from(&bytes[..]),
            Err(DecodeError::UnexpectedEof)
        ));
    }
}
