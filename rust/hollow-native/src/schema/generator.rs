// SPDX-License-Identifier: Apache-2.0

//! Random schemas for round-trip tests.

use super::{Field, FieldType, ListSchema, MapSchema, ObjectSchema, Schema, SetSchema};
use crate::test_util::Rng;

/// Names that exercise the lexer: case, digits, '_', '.', '-' and letters
/// outside ASCII. None is a lower-case keyword, which would print as a
/// scalar field type rather than a reference.
const NAMES: &[&str] = &[
    "Movie",
    "String",
    "Int",
    "Bytes",
    "Long",
    "a",
    "_x",
    "id",
    "title_2",
    "Café",
    "名前",
    "ÿ",
    "Map",
    "List",
    "Set",
    "PrimaryKey",
    "x-y",
];

fn name(rng: &mut Rng) -> String {
    let mut name = (*rng.pick(NAMES)).to_owned();
    if rng.one_in(3) {
        name.push_str(&rng.below(1000).to_string());
    }
    name
}

fn path(rng: &mut Rng) -> String {
    let parts: Vec<String> = (0..1 + rng.index(3)).map(|_| name(rng)).collect();
    parts.join(".")
}

fn paths(rng: &mut Rng) -> Vec<String> {
    if rng.one_in(2) {
        Vec::new()
    } else {
        (0..1 + rng.index(3)).map(|_| path(rng)).collect()
    }
}

fn field_type(rng: &mut Rng) -> FieldType {
    match rng.below(8) {
        0 => FieldType::Int,
        1 => FieldType::Long,
        2 => FieldType::Boolean,
        3 => FieldType::Float,
        4 => FieldType::Double,
        5 => FieldType::String,
        6 => FieldType::Bytes,
        _ => FieldType::Reference(name(rng)),
    }
}

/// A valid schema of a random kind.
pub(crate) fn schema(rng: &mut Rng) -> Schema {
    let schema_name = name(rng);
    let built = match rng.below(4) {
        0 => {
            let mut fields: Vec<Field> = Vec::new();
            for _ in 0..rng.index(6) {
                let field_name = name(rng);
                if fields.iter().all(|f| f.name() != field_name) {
                    fields.push(Field::new(field_name, field_type(rng)));
                }
            }
            ObjectSchema::from_parts(schema_name, fields, paths(rng)).map(Schema::from)
        }
        1 => ListSchema::new(schema_name, name(rng)).map(Schema::from),
        2 => SetSchema::from_parts(schema_name, name(rng), paths(rng)).map(Schema::from),
        _ => MapSchema::from_parts(schema_name, name(rng), name(rng), paths(rng)).map(Schema::from),
    };
    built.expect("generated schemas are valid")
}

/// `n` random schemas.
pub(crate) fn data_model(rng: &mut Rng, n: usize) -> Vec<Schema> {
    (0..n).map(|_| schema(rng)).collect()
}
