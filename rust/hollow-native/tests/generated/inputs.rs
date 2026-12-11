// SPDX-License-Identifier: Apache-2.0

// The inputs of the generator's goldens, shared by `tests/codegen.rs`
// (which compiles the goldens) and `tests/codegen_goldens.rs` (which checks
// their text).

use std::path::PathBuf;

use hollow_native::codegen::Config;
use hollow_native::schema::{
    self, Field, FieldType, ListSchema, MapSchema, ObjectSchema, Schema, SetSchema,
};

/// The goldens, by name: `<name>.rs` is generated from `<name>.hollow`, or
/// from [`awkward_schemas`].
pub(crate) const GOLDENS: &[&str] = &[
    "awkward",
    "catalog",
    "collections",
    "deep",
    "edge-dedup",
    "edge-empty-types",
    "edge-null-sentinels",
    "mapped",
    "method-names",
    "movie",
    "wide-keys",
];

pub(crate) fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/generated")
}

/// The configuration of every golden: the repository's license line.
pub(crate) fn config() -> Config {
    Config::new().header("SPDX-License-Identifier: Apache-2.0")
}

/// The data model of the golden `name`.
pub(crate) fn schemas(name: &str) -> Vec<Schema> {
    if name == "awkward" {
        return awkward_schemas();
    }
    let text = std::fs::read_to_string(dir().join(format!("{name}.hollow"))).unwrap();
    schema::parse_all(&text).unwrap_or_else(|e| panic!("{name}.hollow: {e}"))
}

/// A model of names Rust does not take as they are: prelude names,
/// keywords, names that differ only in case, names with spaces, quotes,
/// line breaks and non-ASCII characters, handles that collide with types,
/// fields named as the handle's methods, collections named unlike the
/// default, nested collections with their own names and hash keys, hash
/// keys explicitly absent, keys in another order than the fields and
/// through references, field paths with commas.
pub(crate) fn awkward_schemas() -> Vec<Schema> {
    let f = |name: &str, t: FieldType| Field::new(name, t);
    let r = |name: &str, target: &str| Field::new(name, FieldType::Reference(target.to_owned()));
    let o = |name: &str, fields: Vec<Field>, key: &[&str]| -> Schema {
        ObjectSchema::new(name, fields, key).unwrap().into()
    };
    vec![
        // `String` that is not Java's boxed string, and `Result`, `Option`.
        o(
            "String",
            vec![f("id", FieldType::Long), f("text", FieldType::String)],
            &[],
        ),
        o("Result", vec![f("value", FieldType::Int)], &[]),
        o(
            "Option",
            vec![r("some", "String"), f("a,b", FieldType::Long)],
            &["a,b"],
        ),
        // A list named `Vec`, of `Option`.
        ListSchema::new("Vec", "Option").unwrap().into(),
        // Names that differ only in case; `FooRef` takes `Foo`'s handle.
        o("Foo", vec![f("x", FieldType::Int)], &[]),
        o("FOO", vec![f("x", FieldType::Long)], &[]),
        o("foo", vec![f("x", FieldType::Double)], &[]),
        o("FooRef", vec![f("y", FieldType::Int)], &[]),
        // Not identifiers at all.
        o(
            "x\"y\n*/ z",
            vec![
                f("type", FieldType::Int),
                f("self", FieldType::Int),
                f("Self", FieldType::Int),
                f("crate", FieldType::Int),
                f("ordinal", FieldType::Long),
                f("read_owned", FieldType::Long),
                f("fooBar", FieldType::Boolean),
                f("foo_bar", FieldType::Boolean),
                f("_name", FieldType::String),
                f("2d", FieldType::Float),
                f("a b", FieldType::Bytes),
                f("q\"\\\n", FieldType::String),
                f("ID", FieldType::Long),
                r("result", "Result"),
                r("vec", "Vec"),
            ],
            &[],
        ),
        o("日本", vec![f("名前", FieldType::String)], &["名前"]),
        // Keys: not in field order, through a reference, with a comma.
        o(
            "Pair",
            vec![f("a", FieldType::Int), f("b", FieldType::Int)],
            &["b", "a"],
        ),
        o(
            "Holder",
            vec![
                r("owner", "Option"),
                r("tags", "Tags"),
                r("tagsByOrdinal", "SetOfTag"),
                r("matrix", "Matrix"),
                r("index", "Index"),
                r("pairs", "ListOfPair"),
                r("boxed", "Integer"),
            ],
            &["owner.a,b"],
        ),
        o("Tag", vec![f("name", FieldType::String)], &["name"]),
        o(
            "Cell",
            vec![f("x", FieldType::Long), f("y", FieldType::Long)],
            &[],
        ),
        o("Integer", vec![f("value", FieldType::Int)], &[]),
        // A set named unlike the default, with the default hash key, and
        // the default-named one hashed by ordinal.
        SetSchema::new("Tags", "Tag", &["name"]).unwrap().into(),
        SetSchema::new("SetOfTag", "Tag", &[]).unwrap().into(),
        // Nested collections with their own names and hash keys.
        SetSchema::new("Rows", "Cell", &["x"]).unwrap().into(),
        ListSchema::new("Matrix", "Rows").unwrap().into(),
        MapSchema::new("Index", "String", "Rows", &["text"])
            .unwrap()
            .into(),
        ListSchema::new("ListOfPair", "Pair").unwrap().into(),
    ]
}
