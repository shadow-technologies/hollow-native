// SPDX-License-Identifier: Apache-2.0

//! The `read-all` digest of the parity suite (`parity/README.md`) over
//! snapshots Java wrote (`tests/data/README.md`), against the digests the
//! Java and Go drivers compute for the same files.

use std::path::PathBuf;

use hollow_native::__spike::{ReadState, TypeState, digest};

fn load(name: &str) -> ReadState {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name);
    let file = std::fs::File::open(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    ReadState::read_snapshot(file).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// The digests and value counts `bench --workload read-all` of the Java
/// and Go drivers report for these snapshots.
#[test]
fn read_all_digest_matches_java_and_go() {
    for (name, digest, values) in [
        ("edge-dedup-snapshot-1.blob", 7_444_841_885_158_217_024, 21),
        (
            "spike-mixed-snapshot-1.blob",
            9_853_099_743_502_953_425,
            240,
        ),
    ] {
        assert_eq!(digest::read_all(&load(name)), (digest, values), "{name}");
    }
}

#[test]
fn mixed_snapshot_has_every_kind_and_several_shards() {
    let state = load("spike-mixed-snapshot-1.blob");
    let shards: Vec<(&str, usize)> = state
        .types()
        .iter()
        .map(|t| (t.name(), t.shard_count()))
        .collect();
    let mut sorted = shards.clone();
    sorted.sort();
    assert_eq!(
        sorted,
        [
            ("Item", 4),
            ("ListOfString", 2),
            ("MapOfStringToString", 2),
            ("SetOfString", 2),
            ("String", 2),
        ]
    );
    let Some(TypeState::Object(items)) = state.type_state("Item") else {
        panic!("no Item type");
    };
    assert_eq!(items.populated().count(), 14);
    let Some(TypeState::Object(strings)) = state.type_state("String") else {
        panic!("no String type");
    };
    let texts: Vec<String> = strings
        .populated()
        .iter()
        .filter_map(|o| strings.read_string(o, 0))
        .map(|s| s.to_owned_string())
        .collect();
    for text in ["emoji 😀", "日本語", "Ünïcödé ✓", "plain ascii text"] {
        assert!(texts.iter().any(|t| t == text), "{text} in {texts:?}");
    }
}
