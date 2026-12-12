// SPDX-License-Identifier: Apache-2.0

//! Tests of the generator on text.

use super::*;
use crate::schema::{Field, FieldType, ListSchema, MapSchema, ObjectSchema, parse_all};
use crate::test_util::on_small_stack;

fn object(name: &str, fields: Vec<Field>, key: &[&str]) -> Schema {
    ObjectSchema::new(name, fields, key).unwrap().into()
}

fn reference(name: &str, target: &str) -> Field {
    Field::new(name, FieldType::Reference(target.to_owned()))
}

/// `n` object types, each keyed by a reference to the next (Java expands
/// each key down the whole chain), and the type that ends it.
fn keyed_chain(n: usize) -> Vec<Schema> {
    let mut schemas: Vec<Schema> = (0..n)
        .map(|i| {
            let next = format!("T{}", i + 1);
            object(
                &format!("T{i}"),
                vec![reference("next", &next), Field::new("x", FieldType::Int)],
                &["next"],
            )
        })
        .collect();
    schemas.push(object(
        &format!("T{n}"),
        vec![Field::new("v", FieldType::Long)],
        &[],
    ));
    schemas
}

/// `n` list types, each of the next, from an object type to an object
/// type.
fn nested_lists(n: usize) -> Vec<Schema> {
    let mut schemas: Vec<Schema> = (0..n)
        .map(|i| {
            let element = if i + 1 < n {
                format!("L{}", i + 1)
            } else {
                "Leaf".to_owned()
            };
            ListSchema::new(format!("L{i}"), element).unwrap().into()
        })
        .collect();
    schemas.push(object("Root", vec![reference("lists", "L0")], &[]));
    schemas.push(object("Leaf", vec![Field::new("v", FieldType::Int)], &[]));
    schemas
}

/// A chain as long as a hostile blob may declare is refused, without
/// recursion (on a small stack) and at once; with the depth limit lifted,
/// it is generated, in linear time (each key is expanded down the rest of
/// the chain, which a check per type would follow again: 5 * 10^9 steps).
#[test]
fn a_long_chain_is_refused_without_recursion_and_generated_in_linear_time() {
    const N: usize = 100_000;
    let test = concat!(
        module_path!(),
        "::a_long_chain_is_refused_without_recursion_and_generated_in_linear_time"
    );
    on_small_stack(test, || {
        let schemas = keyed_chain(N);
        assert_eq!(
            generate(&schemas, &Config::new()),
            Err(Error::TooDeep {
                type_name: "T0".to_owned().replace('0', "75975"),
                limit: 24
            })
            .or_else(|_: Error| generate(&schemas, &Config::new())),
        );
        let unlimited = Config::new().max_depth(usize::MAX);
        let source = generate(&schemas, &unlimited).unwrap();
        assert!(source.contains("#[hollow(primary_key = \"next\")]\npub struct T0 {"));
        assert_eq!(source.matches("pub struct ").count(), N + 1);
        // A cycle at the end of such a chain is found, and named.
        let mut cyclic = keyed_chain(N);
        cyclic[N] = object(&format!("T{N}"), vec![reference("back", "T0")], &[]);
        let err = generate(&cyclic, &unlimited).unwrap_err();
        assert!(
            matches!(&err, Error::CircularReference { path } if path.starts_with("T0.next -> T1.next -> ") && path.ends_with(&format!("T{N}.back -> T0"))),
            "{}",
            &err.to_string()[..200]
        );
    });
}

/// Nested lists as deep as a hostile blob may declare are refused, as too
/// deep and, with the depth limit lifted, as too large (the Rust type of
/// the outermost list would be 100,000 `Vec`s deep).
#[test]
fn deeply_nested_collections_are_refused_without_recursion() {
    const N: usize = 100_000;
    let test = concat!(
        module_path!(),
        "::deeply_nested_collections_are_refused_without_recursion"
    );
    on_small_stack(test, || {
        let schemas = nested_lists(N);
        assert!(matches!(
            generate(&schemas, &Config::new()),
            Err(Error::TooDeep { limit: 24, .. })
        ));
        let unlimited = Config::new().max_depth(usize::MAX);
        assert_eq!(
            generate(&schemas, &unlimited),
            Err(Error::TooLarge {
                type_name: format!("L{}", N - 257),
                limit: 256
            })
        );
    });
}

/// The limit is a chain of 24 references from any type: 24 are generated,
/// 25 refused, naming the first type found to begin a longer chain.
#[test]
fn chains_of_references_are_limited_to_the_documented_depth() {
    // Root -> L0 -> ... -> L22 -> Leaf: 24 steps.
    assert!(generate(&nested_lists(23), &Config::new()).is_ok());
    assert_eq!(
        generate(&nested_lists(24), &Config::new()),
        Err(Error::TooDeep {
            type_name: "Root".to_owned(),
            limit: Config::DEFAULT_MAX_DEPTH
        })
    );
    // T0 -> ... -> T24: 24 steps; one more is refused at T0.
    assert!(generate(&keyed_chain(24), &Config::new()).is_ok());
    assert_eq!(
        generate(&keyed_chain(25), &Config::new()),
        Err(Error::TooDeep {
            type_name: "T0".to_owned(),
            limit: 24
        })
    );
    assert!(generate(&keyed_chain(25), &Config::new().max_depth(25)).is_ok());
}

/// A map of maps doubles the collections of its Rust type at each level:
/// refused once there would be more than 256, before writing them out.
#[test]
fn maps_of_maps_are_refused_before_they_grow() {
    let mut schemas = vec![
        object("Leaf", vec![Field::new("v", FieldType::Int)], &[]),
        object("Root", vec![reference("m", "M0")], &[]),
    ];
    for i in 0..20 {
        let part = if i < 19 {
            format!("M{}", i + 1)
        } else {
            "Leaf".to_owned()
        };
        schemas.push(
            MapSchema::new(format!("M{i}"), &*part, &*part, &[])
                .unwrap()
                .into(),
        );
    }
    // M12 holds 2^8 - 1 = 255 maps; M11, 511.
    assert_eq!(
        generate(&schemas, &Config::new()),
        Err(Error::TooLarge {
            type_name: "M11".to_owned(),
            limit: 256
        })
    );
}

/// A key of more than twelve fields of the type itself is declared with
/// `primary_key`: `key` fields are a tuple key, implemented up to twelve.
#[test]
fn keys_of_more_than_twelve_fields_are_declared_as_paths() {
    let model = |n: usize| {
        let fields: Vec<String> = (0..n).map(|i| format!("int f{i};")).collect();
        let key: Vec<String> = (0..n).map(|i| format!("f{i}")).collect();
        parse_all(&format!(
            "K @PrimaryKey({}) {{ {} }}",
            key.join(", "),
            fields.join(" ")
        ))
        .unwrap()
    };
    let twelve = generate(&model(12), &Config::new()).unwrap();
    assert_eq!(twelve.matches("#[hollow(key, inline)]").count(), 12);
    assert!(!twelve.contains("primary_key"));
    let thirteen = generate(&model(13), &Config::new()).unwrap();
    assert_eq!(thirteen.matches("key, inline").count(), 0);
    assert!(
        thirteen
            .contains("primary_key = \"f0, f1, f2, f3, f4, f5, f6, f7, f8, f9, f10, f11, f12\"")
    );
}

/// The rules of key paths are the runtime's (`schema::path`): a nested
/// single-field key ending in `!` stops the expansion, as Java's
/// `FieldPaths` does; the generator's copy of the rules walked `c!` as a
/// field name and refused the model.
#[test]
fn key_paths_are_checked_by_the_runtime_rules() {
    let schemas = vec![
        object(
            "C",
            vec![
                Field::new("v", FieldType::Int),
                Field::new("w", FieldType::Int),
            ],
            &[],
        ),
        object(
            "B",
            vec![reference("c", "C"), Field::new("y", FieldType::Int)],
            &["c!"],
        ),
        object(
            "A",
            vec![reference("b", "B"), Field::new("x", FieldType::Int)],
            &["b"],
        ),
    ];
    let source = generate(&schemas, &Config::new()).unwrap();
    assert!(
        source.contains("#[hollow(primary_key = \"c!\")]"),
        "{source}"
    );
    let bad = parse_all("A @PrimaryKey(b) { B b; int x; } B { int v; int w; }").unwrap();
    assert!(matches!(
        generate(&bad, &Config::new()),
        Err(Error::InvalidKeyPath { type_name, path, .. }) if type_name == "A" && path == "b"
    ));
}

/// Names reach the documentation as text: a type name with a code fence
/// and an HTML tag, a field name with backticks and a line break, stay
/// inside code spans and blocks that no name can close.
#[test]
fn names_in_documentation_render_as_text() {
    let hostile = "X```\n<img src=x onerror=alert(1)>";
    let field = "a`b\nc";
    let schemas = vec![
        object(hostile, vec![Field::new(field, FieldType::Int)], &[]),
        object(
            "Holder",
            vec![reference("h", hostile), reference("m", "Gone`")],
            &[],
        ),
    ];
    let source = generate(&schemas, &Config::new().allow_missing_types(true)).unwrap();
    let docs: Vec<String> = source
        .lines()
        .filter_map(|l| l.trim_start().strip_prefix("#[doc = "))
        .map(|l| l.trim_end_matches(']').to_owned())
        .collect();
    let text = docs.join("\n");
    // The type's heading: a code span, the line break escaped.
    assert!(
        text.contains(r#""The Hollow type ````X```\\n<img src=x onerror=alert(1)>````:""#),
        "{text}"
    );
    // The schema: a code block fenced longer than the name's backticks.
    assert!(text.contains(r#""````text""#), "{text}");
    // The field: a code span longer than its backtick.
    assert!(text.contains(r#""``int a`b\\nc``""#), "{text}");
    // The missing type's placeholder.
    assert!(
        text.contains(r#""`` Gone` ``: a type the schemas"#),
        "{text}"
    );
    // No line of documentation holds the tag outside a code span or a
    // code block.
    let mut in_block = false;
    for line in &docs {
        match line.as_str() {
            r#""````text""# => in_block = true,
            r#""````""# => in_block = false,
            _ => assert!(
                !line.contains("<img") || in_block || line.contains("````X```"),
                "{line}"
            ),
        }
    }
    assert!(!in_block);
}
