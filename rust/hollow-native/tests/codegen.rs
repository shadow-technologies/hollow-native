// SPDX-License-Identifier: Apache-2.0

//! The generator's goldens, compiled: for each data model of
//! `tests/generated/` (`*.hollow`, and the awkward names of `inputs.rs`),
//! the source `codegen::generate` writes is checked in next to it (`*.rs`,
//! whose text `tests/codegen_goldens.rs` checks), and is compiled here, with
//! `#[derive(Hollow)]`: the schemas the compiled structs describe must be
//! the schemas they were generated from. That is the round trip, on real
//! compiled output.

#![allow(
    dead_code,
    unreachable_pub,
    reason = "the generated models are read in part"
)]

use std::collections::BTreeMap;

use hollow_native::codegen;
use hollow_native::model::{FieldOptions, HollowType, Model};
use hollow_native::schema::Schema;

#[path = "generated/inputs.rs"]
#[rustfmt::skip]
mod inputs;

use inputs::{config, dir, schemas};

#[path = "generated/awkward.rs"]
#[rustfmt::skip]
mod awkward;
#[path = "generated/catalog.rs"]
#[rustfmt::skip]
mod catalog;
#[path = "generated/collections.rs"]
#[rustfmt::skip]
mod collections;
#[path = "generated/deep.rs"]
#[rustfmt::skip]
mod deep;
#[path = "generated/edge-dedup.rs"]
#[rustfmt::skip]
mod edge_dedup;
#[path = "generated/edge-empty-types.rs"]
#[rustfmt::skip]
mod edge_empty_types;
#[path = "generated/edge-null-sentinels.rs"]
#[rustfmt::skip]
mod edge_null_sentinels;
#[path = "generated/mapped.rs"]
#[rustfmt::skip]
mod mapped;
#[path = "../examples/models/mapped.rs"]
mod mapped_model;
#[path = "generated/method-names.rs"]
#[rustfmt::skip]
mod method_names;
#[path = "generated/movie.rs"]
#[rustfmt::skip]
mod movie;
#[path = "generated/wide-keys.rs"]
#[rustfmt::skip]
mod wide_keys;

/// The object mapper's model, as schemas: the golden's input is what the
/// derived `mapped_model` describes.
#[test]
fn the_mapped_golden_is_the_object_mapper_model() {
    let model = Model::<mapped_model::Movie>::new().unwrap();
    let text: Vec<String> = model.schemas().iter().map(Schema::to_string).collect();
    let file = dir().join("mapped.hollow");
    if std::env::var_os("HOLLOW_NATIVE_BLESS").is_some() {
        std::fs::write(&file, text.join("\n") + "\n").unwrap();
    }
    assert_eq!(sorted(model.schemas().to_vec()), sorted(schemas("mapped")));
}

fn sorted(schemas: Vec<Schema>) -> BTreeMap<String, Schema> {
    schemas
        .into_iter()
        .map(|s| (s.name().to_owned(), s))
        .collect()
}

/// The schemas of `T`'s model, added to `out`; a type met twice must be
/// the same schema.
fn collect<T: HollowType>(out: &mut BTreeMap<String, Schema>) {
    collect_with::<T>(FieldOptions::new(), out);
}

fn collect_with<T: HollowType>(options: FieldOptions, out: &mut BTreeMap<String, Schema>) {
    let model = Model::<T>::with_options(options)
        .unwrap_or_else(|e| panic!("{}: {e}", std::any::type_name::<T>()));
    for schema in model.schemas() {
        if let Some(previous) = out.insert(schema.name().to_owned(), schema.clone()) {
            assert_eq!(&previous, schema);
        }
    }
}

/// Asserts that the roots' models describe exactly the golden's schemas.
macro_rules! round_trip {
    ($test:ident, $golden:literal, $module:ident, [$($root:ident),* $(,)?]) => {
        #[test]
        fn $test() {
            let mut described = BTreeMap::new();
            $(collect::<$module::$root>(&mut described);)*
            assert_eq!(described, sorted(schemas($golden)));
        }
    };
}

round_trip!(movie_round_trips, "movie", movie, [Movie, HString]);
round_trip!(catalog_round_trips, "catalog", catalog, [Title]);
round_trip!(
    collections_round_trips,
    "collections",
    collections,
    [Catalog]
);
round_trip!(edge_dedup_round_trips, "edge-dedup", edge_dedup, [Movie]);
round_trip!(
    edge_empty_types_round_trips,
    "edge-empty-types",
    edge_empty_types,
    [Holder]
);
round_trip!(
    edge_null_sentinels_round_trips,
    "edge-null-sentinels",
    edge_null_sentinels,
    [Sentinel]
);
round_trip!(mapped_round_trips, "mapped", mapped, [Movie]);
// Chains of 24 references, the generator's default limit, through structs
// keyed by the next one and through nested lists, sets and maps: they
// compile at Rust's default recursion limit.
round_trip!(deep_round_trips, "deep", deep, [Chain0, Nest]);
// Fields named after trait methods and the handle's own methods.
round_trip!(
    method_names_round_trip,
    "method-names",
    method_names,
    [Methods]
);
// Keys of seven and twelve `key` fields (typed tuples), and of thirteen
// (`primary_key`).
round_trip!(
    wide_keys_round_trip,
    "wide-keys",
    wide_keys,
    [Seven, Twelve, Thirteen]
);
round_trip!(
    awkward_round_trips,
    "awkward",
    awkward,
    [Holder, Pair, XYZ, Record, FOO, Foo, Foo2, FooRef]
);

/// A collection type nobody references is read as the root of a model of
/// the Rust type and options `codegen::names` gives.
#[test]
fn names_give_each_type_its_rust_form() {
    let names = codegen::names(&schemas("collections"), &config()).unwrap();
    let by_name: BTreeMap<&str, &codegen::TypeNames> =
        names.iter().map(|n| (n.name(), n)).collect();
    assert_eq!(
        by_name["SetOfInteger"].rust_type(),
        "::hollow_native::model::SetOf<Integer>"
    );
    assert_eq!(
        by_name["SetOfInteger"].options(),
        "::hollow_native::model::FieldOptions::new().with_hash_key(&[])"
    );
    const SET_OF_INTEGER: FieldOptions = FieldOptions::new().with_hash_key(&[]);
    let mut described = BTreeMap::new();
    collect_with::<hollow_native::model::SetOf<collections::Integer>>(
        SET_OF_INTEGER,
        &mut described,
    );
    let set = &described["SetOfInteger"];
    assert_eq!(set.to_string(), "SetOfInteger Set<Integer>;");
    assert_eq!(by_name["Catalog"].getters()[..2], ["id", "tags"]);
}

/// The generated structs work end to end: fields named after trait
/// methods read back and print, and keys of seven and twelve fields are
/// typed tuples a primary key index takes; one of thirteen is looked up
/// with dynamically typed keys.
#[test]
fn generated_structs_with_method_names_and_wide_keys_read_back() {
    use hollow_native::model::{PrimaryKeyIndex, UniqueIndex};
    use hollow_native::read::ReadState;
    use hollow_native::write::WriteState;

    let methods = method_names::Methods {
        clone: Some(1),
        fmt: Some(2),
        to_string: Some(3),
        ordinal_: Some(4),
        located_: Some(5),
        read_owned_: Some(6),
        text: Some(method_names::HString {
            value: Some("text".to_owned()),
        }),
        ..Default::default()
    };
    let seven = wide_keys::Seven {
        a: Some(1),
        b: Some(2),
        c: Some("c".to_owned()),
        d: Some(true),
        e: Some(5),
        f: Some(vec![6]),
        g: Some(7),
        value: Some(70),
    };
    let twelve = wide_keys::Twelve {
        k0: Some(0),
        k1: Some(1),
        k2: Some(2),
        k3: Some(3),
        k4: Some(4),
        k5: Some(5),
        k6: Some(6),
        k7: Some(7),
        k8: Some(8),
        k9: Some(9),
        k10: Some(10),
        k11: Some(11),
    };
    let thirteen = wide_keys::Thirteen {
        k0: Some(0),
        k1: Some(1),
        k2: Some(2),
        k3: Some(3),
        k4: Some(4),
        k5: Some(5),
        k6: Some(6),
        k7: Some(7),
        k8: Some(8),
        k9: Some(9),
        k10: Some(10),
        k11: Some(11),
        k12: Some(12),
        value: Some(1300),
    };
    let mut state = WriteState::new();
    {
        let mut writer = state.writer();
        writer.add(&methods).unwrap();
        writer.add(&seven).unwrap();
        writer.add(&twelve).unwrap();
        writer.add(&thirteen).unwrap();
    }
    let mut blob = Vec::new();
    state.write_snapshot(&mut blob).unwrap();
    let read = ReadState::read_snapshot(&blob[..]).unwrap();

    let view = Model::<method_names::Methods>::new().unwrap().bind(&read);
    let handle = view.all().next().unwrap();
    assert_eq!(
        (handle.clone(), handle.fmt(), handle.to_string()),
        (Some(1), Some(2), Some(3))
    );
    assert_eq!(handle.ordinal(), 0);
    assert_eq!(
        (handle.ordinal_(), handle.located_(), handle.read_owned_()),
        (Some(4), Some(5), Some(6))
    );
    let debug = format!("{handle:?}");
    assert!(
        debug.contains("clone: Some(1), clone_from: None, fmt: Some(2)"),
        "{debug}"
    );
    assert_eq!(handle.read_owned().unwrap(), methods);

    let sevens = PrimaryKeyIndex::new(&Model::<wide_keys::Seven>::new().unwrap(), &read).unwrap();
    let found = sevens.find((1, 2, "c", true, 5, &[6u8][..], 7)).unwrap();
    assert_eq!(found.value(), Some(70));
    let twelves = PrimaryKeyIndex::new(&Model::<wide_keys::Twelve>::new().unwrap(), &read).unwrap();
    assert!(
        twelves
            .find((0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11))
            .is_some()
    );
    assert!(
        twelves
            .find((0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12))
            .is_none()
    );
    let thirteens =
        UniqueIndex::primary_key(&Model::<wide_keys::Thirteen>::new().unwrap(), &read).unwrap();
    let key: [hollow_native::read::KeyValue<'_>; 13] =
        std::array::from_fn(|i| hollow_native::read::KeyValue::Int(i as i32));
    assert_eq!(thirteens.find(&key[..]).and_then(|t| t.value()), Some(1300));
}
