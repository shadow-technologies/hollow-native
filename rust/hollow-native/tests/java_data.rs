// SPDX-License-Identifier: Apache-2.0

//! Reads data written by Java Hollow (see `tests/data/README.md` for how it
//! was produced) through the public API.

use std::collections::BTreeSet;
use std::path::PathBuf;

use hollow_native::blob::{BlobHeader, HEADER_VERSION};
use hollow_native::schema::{self, Schema};

fn data(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()))
}

fn header(name: &str) -> BlobHeader {
    BlobHeader::read_from(&data(name)[..]).unwrap_or_else(|err| panic!("{name}: {err}"))
}

/// The data model of the scenario `parity/scenarios/edge-dedup.json`, in the
/// order Java's producer writes its schemas.
const EDGE_DEDUP_MODEL: &str = "String {\n\tstring value;\n}\n\
    ListOfString List<String>;\n\
    Movie @PrimaryKey(id) {\n\tlong id;\n\tString title;\n\tListOfString tags;\n}\n";

#[test]
fn reads_java_snapshot_and_delta_headers() {
    let snapshot = header("edge-dedup-snapshot-1.blob");
    let delta = header("edge-dedup-delta-1-2.blob");
    let reverse = header("edge-dedup-reversedelta-2-1.blob");

    let model = schema::parse_all(EDGE_DEDUP_MODEL).unwrap();
    for (name, header) in [
        ("snapshot", &snapshot),
        ("delta", &delta),
        ("reverse delta", &reverse),
    ] {
        assert_eq!(header.schemas, model, "schemas of the {name}");
        let tags: BTreeSet<&str> = header.tags.keys().map(String::as_str).collect();
        assert_eq!(
            tags,
            BTreeSet::from([
                "hollow.blob.to.version",
                "hollow.delta.chain.version.counter",
                "hollow.metric.cycle.start",
                "hollow.partitioned.ordinal.map",
                "hollow.schema.hash",
            ]),
            "tags of the {name}"
        );
        assert_eq!(header.tags["hollow.schema.hash"], "-2131817188");
    }
    assert_eq!(snapshot.tags["hollow.blob.to.version"], "1");
    assert_eq!(delta.tags["hollow.blob.to.version"], "2");
    assert_eq!(reverse.tags["hollow.blob.to.version"], "1");

    // The first snapshot of a producer follows no state.
    assert_eq!(snapshot.origin_randomized_tag, -1);
    assert_ne!(snapshot.destination_randomized_tag, -1);
    // The delta leads from the snapshot's state, the reverse delta back.
    assert_eq!(
        delta.origin_randomized_tag,
        snapshot.destination_randomized_tag
    );
    assert_eq!(
        reverse.origin_randomized_tag,
        delta.destination_randomized_tag
    );
    assert_eq!(
        reverse.destination_randomized_tag,
        snapshot.destination_randomized_tag
    );
}

/// Writing a header Java wrote gives Java's bytes, but for the order of the
/// tags: Java writes them in hash map order, and this crate in name order.
#[test]
fn rewritten_java_headers_keep_their_structure() {
    for name in [
        "edge-dedup-snapshot-1.blob",
        "edge-dedup-delta-1-2.blob",
        "edge-dedup-reversedelta-2-1.blob",
    ] {
        let original = data(name);
        let header = BlobHeader::read_from(&original[..]).unwrap();
        let mut rewritten = Vec::new();
        header.write_to(&mut rewritten).unwrap();

        assert_eq!(
            BlobHeader::read_from(&rewritten[..]).unwrap(),
            header,
            "{name}"
        );
        // Everything before the tags, the schemas included, is Java's bytes.
        let tag_bytes: usize = 2 + header
            .tags
            .iter()
            .map(|(k, v)| 4 + k.len() + v.len())
            .sum::<usize>();
        let before_tags = rewritten.len() - tag_bytes;
        assert_eq!(rewritten[..before_tags], original[..before_tags], "{name}");
        // The tags take the same bytes, in another order.
        let mut ours = rewritten[before_tags..].to_vec();
        let mut theirs = original[before_tags..rewritten.len()].to_vec();
        ours.sort_unstable();
        theirs.sort_unstable();
        assert_eq!(ours, theirs, "{name}");
        // A snapshot or delta continues with its number of type states.
        assert_eq!(original[rewritten.len()], 3, "{name}");
    }
}

/// Schemas Java's HollowSchema.writeTo wrote, from
/// `go/testdata/java-fixtures/schemas`.
#[test]
fn reads_java_schemas() {
    let cases = [
        (
            "Movie.schema.bin",
            "Movie @PrimaryKey(id) {\n\tlong id;\n\tstring title;\n\tint rating;\n\tPerson director;\n}",
        ),
        ("MovieList.schema.bin", "MovieList List<Movie>;"),
        ("MovieSet.schema.bin", "MovieSet Set<Movie> @HashKey(id);"),
        (
            "MovieMap.schema.bin",
            "MovieMap Map<String,Movie> @HashKey(id);",
        ),
    ];
    for (file, text) in cases {
        let bytes = data(&format!("schemas/{file}"));
        let schema = Schema::read_binary(&bytes[..]).unwrap_or_else(|err| panic!("{file}: {err}"));
        assert_eq!(schema.to_string(), text);
        let mut written = Vec::new();
        schema.write_binary(&mut written).unwrap();
        assert_eq!(written, bytes, "{file} written back");
    }
}

#[test]
fn header_version_is_javas() {
    assert_eq!(
        &data("edge-dedup-snapshot-1.blob")[..4],
        &HEADER_VERSION.to_be_bytes()
    );
}
