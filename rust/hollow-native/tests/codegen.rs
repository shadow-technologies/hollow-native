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
#[path = "generated/movie.rs"]
#[rustfmt::skip]
mod movie;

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
