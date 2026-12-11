// SPDX-License-Identifier: Apache-2.0

//! Unit tests of the parser and the expansion, on token streams: what the
//! derive accepts, what each refusal says, and the shape of what it emits.
//! That the expansion compiles and maps as documented is tested where the
//! runtime is, in `hollow-native` (`tests/model.rs`, the examples, the
//! generated code of `tests/generated/`).

use proc_macro2::TokenStream;
use quote::quote;

use crate::derive;
use crate::item::{Item, lower_camel_case};

/// The expansion of `input`, as text without spaces, or the panic of an
/// unexpected error.
fn expand(input: TokenStream) -> String {
    match derive(input) {
        Ok(out) => out.to_string().replace(' ', ""),
        Err(e) => panic!("refused: {e}"),
    }
}

/// The message of the error `input` is refused with.
fn refused(input: TokenStream) -> String {
    match derive(input) {
        Ok(out) => panic!("accepted: {out}"),
        Err(e) => e.to_string(),
    }
}

/// Asserts that `input` is refused with a message containing each of
/// `parts`.
#[track_caller]
fn assert_refused(input: TokenStream, parts: &[&str]) {
    let message = refused(input);
    for part in parts {
        assert!(
            message.contains(part),
            "{message:?} does not contain {part:?}"
        );
    }
}

fn parse(input: TokenStream) -> Item {
    Item::parse(&syn::parse2(input).unwrap()).unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn field_names_are_lower_camel_case() {
    for (rust, hollow) in [
        ("release_year", "releaseYear"),
        ("id", "id"),
        ("crew_by_name", "crewByName"),
        ("_name", "_name"),
        ("__x_y", "__xY"),
        ("x2_y", "x2Y"),
        ("type_", "type"),
        ("a__b", "aB"),
        ("already_Camel", "alreadyCamel"),
        ("ünï_çode", "ünïÇode"),
    ] {
        assert_eq!(lower_camel_case(rust), hollow, "{rust}");
    }
}

#[test]
fn a_struct_is_parsed_into_its_model() {
    let Item::Struct(s) = parse(quote! {
        #[hollow(name = "Film", shards = 4)]
        #[hollow(handle = "FilmHandle")]
        pub struct Movie {
            #[hollow(key)]
            id: i64,
            #[hollow(inline, name = "movieTitle")]
            title: String,
            release_year: i32,
            r#type: String,
            #[hollow(skip)]
            cache: String,
            #[hollow(type_name = "Cast", hash_key = ["a, b", " c "], shards = 2)]
            cast: SetOf<Person>,
        }
    }) else {
        panic!("not a struct")
    };
    assert_eq!(s.type_name, "Film");
    assert_eq!(s.handle, "FilmHandle");
    assert_eq!(s.shards, Some(4));
    assert_eq!(s.primary_key, ["id"]);
    assert!(s.key_fields);
    let names: Vec<Option<&str>> = s
        .fields
        .iter()
        .map(|f| f.mapped.as_ref().map(|m| m.name.as_str()))
        .collect();
    assert_eq!(
        names,
        [
            Some("id"),
            Some("movieTitle"),
            Some("releaseYear"),
            Some("type"),
            None,
            Some("cast")
        ]
    );
    let cast = s.fields[5].mapped.as_ref().unwrap();
    assert_eq!(cast.options.type_name.as_ref().unwrap().value, "Cast");
    assert_eq!(
        cast.options.hash_key.as_ref().unwrap().value,
        ["a, b", " c "]
    );
    assert_eq!(cast.options.shards.as_ref().unwrap().value, 2);
    assert!(s.fields[1].mapped.as_ref().unwrap().inline);
}

#[test]
fn key_paths_are_split_at_commas_and_trimmed() {
    let Item::Struct(s) = parse(quote! {
        #[hollow(primary_key = " country.code ,year ")]
        struct Release { country: Country, year: i32 }
    }) else {
        panic!("not a struct")
    };
    assert_eq!(s.primary_key, ["country.code", "year"]);
    assert!(!s.key_fields);
    // An empty hash key is none (hashed by ordinal), in either form.
    for input in [
        quote!(
            struct S {
                #[hollow(hash_key = "")]
                s: SetOf<T>,
            }
        ),
        quote!(
            struct S {
                #[hollow(hash_key = [])]
                s: SetOf<T>,
            }
        ),
    ] {
        let Item::Struct(s) = parse(input) else {
            panic!()
        };
        let hash_key = &s.fields[0].mapped.as_ref().unwrap().options.hash_key;
        assert!(hash_key.as_ref().unwrap().value.is_empty());
    }
}

#[test]
fn nested_part_options_are_parsed_at_any_depth() {
    let Item::Struct(s) = parse(quote! {
        struct S {
            #[hollow(type_name = "Outer", element(type_name = "Mid", hash_key = "", element(type_name = "Inner")))]
            a: Vec<SetOf<Vec<T>>>,
            #[hollow(map_key(type_name = "K", shards = 8), map_value(hash_key = "x"))]
            b: MapOf<SetOf<T>, SetOf<U>>,
        }
    }) else {
        panic!("not a struct")
    };
    let a = &s.fields[0].mapped.as_ref().unwrap().options;
    let mid = &a.element.as_ref().unwrap().value;
    assert_eq!(mid.type_name.as_ref().unwrap().value, "Mid");
    assert!(mid.hash_key.as_ref().unwrap().value.is_empty());
    let inner = &mid.element.as_ref().unwrap().value;
    assert_eq!(inner.type_name.as_ref().unwrap().value, "Inner");
    let b = &s.fields[1].mapped.as_ref().unwrap().options;
    assert_eq!(
        b.map_key
            .as_ref()
            .unwrap()
            .value
            .shards
            .as_ref()
            .unwrap()
            .value,
        8
    );
    assert_eq!(
        b.map_value
            .as_ref()
            .unwrap()
            .value
            .hash_key
            .as_ref()
            .unwrap()
            .value,
        ["x"]
    );
}

#[test]
fn an_enum_is_parsed_into_its_variants() {
    let Item::Enum(e) = parse(quote! {
        #[hollow(name = "Kind", crate = "::other::hollow")]
        enum Genre { #[hollow(name = "DRAMA")] Drama, Comedy = 3 }
    }) else {
        panic!("not an enum")
    };
    assert_eq!(e.type_name, "Kind");
    let variants: Vec<(String, &str)> = e
        .variants
        .iter()
        .map(|(v, n)| (v.to_string(), n.as_str()))
        .collect();
    assert_eq!(
        variants,
        [
            ("Drama".to_owned(), "DRAMA"),
            ("Comedy".to_owned(), "Comedy")
        ]
    );
    let krate = &e.krate;
    assert_eq!(
        quote!(#krate).to_string().replace(' ', ""),
        "::other::hollow"
    );
}

#[test]
fn the_struct_expansion_has_every_item() {
    let out = expand(quote! {
        pub(crate) struct Movie {
            #[hollow(key)]
            pub id: i64,
            #[hollow(key, inline)]
            title: String,
            #[hollow(element(type_name = "TagSet", hash_key = ""))]
            tags: Vec<SetOf<Tag>>,
            #[hollow(skip)]
            cache: String,
        }
    });
    for part in [
        // The handle, with the struct's visibility, outside the block.
        "pub(crate)structMovieRef<'a>{view:&'a<Movieas::hollow_native::model::HollowType>::TypeView,at:::hollow_native::model::RecordAt<'a>,}",
        "impl::core::marker::CopyforMovieRef<'_>{}",
        // The block imports the runtime module only.
        "const_:()={use::hollow_native::modelas__model;",
        "impl__model::HollowTypeforMovie{",
        "type_name()->::std::borrow::Cow<'static,str>{::std::borrow::Cow::Borrowed(\"Movie\")}",
        "__model::ObjectOptions::new().with_primary_key(&[\"id\",\"title\"])",
        "object.field::<i64,__model::Standard>(\"id\",&__model::FieldOptions::new())?;",
        "object.field::<String,__model::Inline>(\"title\",&__model::FieldOptions::new())?;",
        // A part's options are a constant of their own.
        "const__HOLLOW_FIELD_2_ELEMENT:__model::FieldOptions=__model::FieldOptions::new().with_type_name(\"TagSet\").with_hash_key(&[]);",
        "const__HOLLOW_FIELD_2:__model::FieldOptions=__model::FieldOptions::new().with_element(&__HOLLOW_FIELD_2_ELEMENT);",
        "impl__model::FieldforMovie{",
        "impl__model::PrimaryKeyforMovie{typeKey<'k>=(<i64as__model::KeyField>::Key<'k>,<Stringas__model::KeyField>::Key<'k>,);}",
        // Each getter has its field's visibility: `id` is public, `title`
        // private to the module.
        "#[inline(always)]pubfnid(self)->::core::option::Option<<i64as__model::Field<__model::Standard>>::Value<'a>>",
        "#[inline(always)]fntitle(self)->",
        // Getters are called by path, never as methods: a field named
        // after a trait method (`clone`) would call the trait's.
        "read_owned(MovieRef::id(value))",
        ".field(\"title\",&MovieRef::title(*this))",
        // A referenced record is located once for all its fields.
        "pub(crate)fnlocated(self)->Self{MovieRef{view:self.view,at:self.view.locate(self.at)}}",
        "letvalue=MovieRef::located(value);",
        // No method of a prelude trait is called as a method: the
        // expansion compiles under `#![no_implicit_prelude]`.
        "::core::iter::Iterator::map(view.all(),",
        // `deprecated` fields and structs do not warn from the expansion.
        "#[allow(deprecated)]const_:()={",
        "cache:::core::default::Default::default(),",
        "pub(crate)fnread_owned(self)",
        "pub(crate)fnordinal(self)",
    ] {
        assert!(out.contains(part), "missing {part}\nin {out}");
    }
    // The skipped field has no getter and is not described.
    assert!(!out.contains("fncache"), "{out}");
    assert!(!out.contains("\"cache\""), "{out}");
}

#[test]
fn the_expansion_names_nothing_a_user_can_shadow() {
    // Every path outside the runtime module is absolute, and the block
    // imports nothing else: a user's `Result`, `Option`, `Inline`, `Ordinal`
    // or `Default` cannot change its meaning.
    let out = expand(quote! {
        #[hollow(crate = "crate::hn")]
        struct S { a: i32, #[hollow(skip)] b: u8 }
    });
    // The code without its string literals (docs and names).
    let mut code = String::new();
    let mut in_string = false;
    let mut escaped = false;
    for c in out.chars() {
        match (in_string, escaped, c) {
            (true, false, '\\') => escaped = true,
            (true, true, _) => escaped = false,
            (_, _, '"') => in_string = !in_string,
            (false, _, c) => code.push(c),
            _ => {}
        }
    }
    let out = code;
    for word in [
        "Result", "Option", "Default", "Cow", "Ordinal", "Iterator", "Clone", "Copy",
    ] {
        for (i, _) in out.match_indices(word) {
            let before = &out[..i];
            let after = out[i + word.len()..].chars().next();
            if before.ends_with(|c: char| c.is_alphanumeric() || c == '_')
                || after.is_some_and(|c| c.is_alphanumeric() || c == '_')
            {
                continue; // part of another identifier (`ObjectOptions`)
            }
            assert!(
                before.ends_with("::") || before.ends_with("Some") || before.ends_with("__model::"),
                "{word} at {i} is not qualified: {}",
                &out[i.saturating_sub(40)..i + word.len()]
            );
        }
    }
    assert!(out.contains("usecrate::hn::modelas__model;"), "{out}");
    assert!(!out.contains("::hollow_native"), "{out}");
}

#[test]
fn a_struct_without_key_fields_has_no_typed_key() {
    let out = expand(quote! {
        #[hollow(primary_key = "a.b")]
        struct S { a: T }
    });
    assert!(!out.contains("PrimaryKeyfor"), "{out}");
    assert!(out.contains("with_primary_key(&[\"a.b\"])"), "{out}");
    let out = expand(quote!(
        struct Empty {}
    ));
    assert!(
        out.contains(
            "type TypeView=__model::ObjectView<()>;"
                .replace(' ', "")
                .as_str()
        )
    );
}

#[test]
fn the_enum_expansion_maps_names_both_ways() {
    let out = expand(quote! {
        enum Genre { #[hollow(name = "DRAMA")] Drama, Comedy }
    });
    for part in [
        "cx.one_field(\"_name\",::hollow_native::schema::FieldType::String)",
        "Genre::Drama=>\"DRAMA\",Genre::Comedy=>\"Comedy\",",
        // `name` takes `&self`: the enum need not be `Copy`.
        "fnname(&self)->&'staticstr{matchself{",
        "constNAMES:&'static[&'staticstr]=&[\"DRAMA\",\"Comedy\"];",
        "0usize=>::core::option::Option::Some(Genre::Drama),1usize=>::core::option::Option::Some(Genre::Comedy),",
        // Each record's variant is looked up when the type is bound.
        "cx.enumeration::<Genre>()",
        "impl__model::KeyFieldforGenre{typeKey<'k>=&'kstr;}",
    ] {
        assert!(out.contains(part), "missing {part}\nin {out}");
    }
    expand(quote!(
        enum Never {}
    ));
}

#[test]
fn refused_shapes_say_so() {
    assert_refused(
        quote!(
            struct S<T> {
                a: T,
            }
        ),
        &["generic parameters or lifetimes"],
    );
    assert_refused(
        quote!(
            struct S<'a> {
                a: &'a str,
            }
        ),
        &["generic parameters or lifetimes"],
    );
    assert_refused(
        quote!(
            struct S
            where
                Self: Sized,
            {
                a: i32,
            }
        ),
        &["generic"],
    );
    assert_refused(
        quote!(
            struct S(i64);
        ),
        &["tuple struct", "named fields"],
    );
    assert_refused(
        quote!(
            struct S;
        ),
        &["unit struct", "struct Empty {}"],
    );
    assert_refused(quote!(union U { a: u32 }), &["union"]);
    assert_refused(
        quote!(
            enum E {
                A(i32),
            }
        ),
        &["cannot have fields"],
    );
    assert_refused(
        quote!(
            enum E {
                A { x: i32 },
            }
        ),
        &["cannot have fields"],
    );
}

#[test]
fn unknown_and_misplaced_options_are_refused() {
    assert_refused(
        quote!(
            struct S {
                #[hollow(nmae = "x")]
                a: i32,
            }
        ),
        &["unknown option `nmae`", "`name`, `key`, `inline`"],
    );
    assert_refused(
        quote!(
            #[hollow(key)]
            struct S {
                a: i32,
            }
        ),
        &["`key` does not apply to a struct", "#[hollow(key)]"],
    );
    assert_refused(
        quote!(
            struct S {
                #[hollow(primary_key = "a")]
                a: i32,
            }
        ),
        &["`primary_key` does not apply to a field", "#[hollow(key)]"],
    );
    assert_refused(
        quote!(
            #[hollow(type_name = "X")]
            struct S {
                a: i32,
            }
        ),
        &["`name = \"...\"`"],
    );
    assert_refused(
        quote!(
            enum E {
                #[hollow(key)]
                A,
            }
        ),
        &["`key` does not apply to an enum variant"],
    );
    assert_refused(
        quote!(
            #[hollow(handle = "H")]
            enum E {
                A,
            }
        ),
        &["`handle` does not apply to an enum"],
    );
    assert_refused(
        quote!(
            struct S {
                #[hollow(element(name = "x"))]
                a: Vec<Vec<i32>>,
            }
        ),
        &["`name` does not apply to a collection part"],
    );
    assert_refused(
        quote!(
            struct S {
                #[hollow(a::b)]
                a: i32,
            }
        ),
        &["unknown option"],
    );
    assert_refused(
        quote!(
            #[hollow]
            struct S {
                a: i32,
            }
        ),
        &["in parentheses"],
    );
}

#[test]
fn options_given_twice_are_refused() {
    assert_refused(
        quote!(
            struct S {
                #[hollow(inline, inline)]
                a: String,
            }
        ),
        &["`inline` is given twice"],
    );
    assert_refused(
        quote!(
            struct S {
                #[hollow(name = "x")]
                #[hollow(name = "y")]
                a: i32,
            }
        ),
        &["`name` is given twice"],
    );
    assert_refused(
        quote!(
            #[hollow(shards = 2)]
            #[hollow(shards = 2)]
            struct S {
                a: i32,
            }
        ),
        &["`shards` is given twice"],
    );
}

#[test]
fn values_of_the_wrong_form_are_refused() {
    assert_refused(
        quote!(
            struct S {
                #[hollow(name)]
                a: i32,
            }
        ),
        &["`name` takes a string"],
    );
    assert_refused(
        quote!(
            struct S {
                #[hollow(name = 3)]
                a: i32,
            }
        ),
        &["`name` takes a string"],
    );
    assert_refused(
        quote!(
            struct S {
                #[hollow(name = "")]
                a: i32,
            }
        ),
        &["`name` cannot be empty"],
    );
    assert_refused(
        quote!(
            #[hollow(name = "")]
            struct S {
                a: i32,
            }
        ),
        &["cannot be empty"],
    );
    assert_refused(
        quote!(
            struct S {
                #[hollow(type_name = "")]
                a: T,
            }
        ),
        &["`type_name` cannot be empty"],
    );
    assert_refused(
        quote!(
            struct S {
                #[hollow(key = "yes")]
                a: i32,
            }
        ),
        &["`key` takes no value"],
    );
    assert_refused(
        quote!(
            #[hollow(shards = "4")]
            struct S {
                a: i32,
            }
        ),
        &["positive power of two"],
    );
    assert_refused(
        quote!(
            #[hollow(shards = 3)]
            struct S {
                a: i32,
            }
        ),
        &["`shards = 3` is not a power of two"],
    );
    assert_refused(
        quote!(
            struct S {
                #[hollow(shards = 0)]
                a: Vec<i32>,
            }
        ),
        &["`shards = 0` is not a power of two"],
    );
    assert_refused(
        quote!(
            #[hollow(primary_key = "")]
            struct S {
                a: i32,
            }
        ),
        &["at least one field path"],
    );
    assert_refused(
        quote!(
            #[hollow(primary_key = "a,,b")]
            struct S {
                a: i32,
            }
        ),
        &["cannot be empty"],
    );
    assert_refused(
        quote!(
            #[hollow(primary_key = [""])]
            struct S {
                a: i32,
            }
        ),
        &["cannot be empty"],
    );
    assert_refused(
        quote!(
            struct S {
                #[hollow(hash_key = 1)]
                a: SetOf<T>,
            }
        ),
        &["takes field paths"],
    );
    assert_refused(
        quote!(
            #[hollow(handle = "not an ident")]
            struct S {
                a: i32,
            }
        ),
        &["an identifier"],
    );
    assert_refused(
        quote!(
            #[hollow(handle = "S")]
            struct S {
                a: i32,
            }
        ),
        &["must differ"],
    );
    assert_refused(
        quote!(
            #[hollow(crate = "a b")]
            struct S {
                a: i32,
            }
        ),
        &["path of `hollow_native`"],
    );
    assert_refused(
        quote!(
            struct S {
                #[hollow(element = "x")]
                a: Vec<Vec<i32>>,
            }
        ),
        &["in parentheses"],
    );
}

#[test]
fn conflicting_options_are_refused() {
    assert_refused(
        quote!(
            struct S {
                #[hollow(inline, type_name = "T")]
                a: String,
            }
        ),
        &["`inline` field is stored in the record"],
    );
    assert_refused(
        quote!(
            struct S {
                #[hollow(inline, element(type_name = "T"))]
                a: String,
            }
        ),
        &["`inline`"],
    );
    assert_refused(
        quote!(
            struct S {
                #[hollow(skip, key)]
                a: i32,
            }
        ),
        &["`skip` field", "no other option"],
    );
    assert_refused(
        quote!(
            struct S {
                #[hollow(name = "x", skip)]
                a: i32,
            }
        ),
        &["`skip` field"],
    );
    assert_refused(
        quote!(
            #[hollow(primary_key = "a")]
            struct S {
                #[hollow(key)]
                a: i32,
            }
        ),
        &["`key` on a field and `primary_key` on the struct"],
    );
}

#[test]
fn names_used_twice_are_refused() {
    assert_refused(
        quote!(
            struct S {
                release_year: i32,
                #[hollow(name = "releaseYear")]
                year: i32,
            }
        ),
        &["two fields map to the Hollow field `releaseYear`"],
    );
    assert_refused(
        quote!(
            struct S {
                a_b: i32,
                a__b: i32,
            }
        ),
        &["`aB`"],
    );
    assert_refused(
        quote!(
            enum E {
                #[hollow(name = "B")]
                A,
                B,
            }
        ),
        &["two variants are written as `B`"],
    );
}

#[test]
fn fields_named_as_handle_methods_are_refused() {
    assert_refused(
        quote!(
            struct S {
                ordinal: i32,
            }
        ),
        &["cannot be named `ordinal`", "#[hollow(name = \"ordinal\")]"],
    );
    assert_refused(
        quote!(
            struct S {
                r#read_owned: i32,
            }
        ),
        &["cannot be named `read_owned`"],
    );
    assert_refused(
        quote!(
            struct S {
                located: i32,
            }
        ),
        &["cannot be named `located`"],
    );
    // A skipped field has no getter.
    expand(quote!(
        struct S {
            a: i32,
            #[hollow(skip)]
            ordinal: u32,
        }
    ));
}

#[test]
fn self_reference_is_refused() {
    for input in [
        quote!(
            struct Node {
                next: Option<Box<Node>>,
            }
        ),
        quote!(
            struct Node {
                children: Vec<Self>,
            }
        ),
        quote!(
            struct Node {
                by_name: HashMap<String, Arc<Node>>,
            }
        ),
        quote!(
            struct Node {
                pair: (i32, Node),
            }
        ),
        quote!(
            struct Node {
                s: SetOf<Self::Assoc>,
            }
        ),
    ] {
        assert_refused(
            input,
            &["`Node` refers to itself", "no circular references"],
        );
    }
    // Another type of the same name, by path, is not the struct.
    expand(quote!(
        struct Node {
            other: tree::Node,
        }
    ));
    expand(quote!(
        struct Node {
            other: ::tree::Node,
        }
    ));
    // A skipped field is not mapped.
    expand(quote!(
        struct Node {
            a: i32,
            #[hollow(skip)]
            parent: Option<Box<Node>>,
        }
    ));
}

/// A typed key is a tuple of the key fields' key forms, implemented up to
/// twelve: a thirteenth `key` field is refused, pointing to `primary_key`
/// (it failed with E0277 inside the expansion).
#[test]
fn more_than_twelve_key_fields_are_refused() {
    let fields = |n: usize| {
        let fields = (0..n).map(|i| {
            let ident = syn::Ident::new(&format!("f{i}"), proc_macro2::Span::call_site());
            quote!(#[hollow(key)] #ident: i32,)
        });
        quote!(struct K { #(#fields)* })
    };
    let out = expand(fields(12));
    assert!(out.contains("impl__model::PrimaryKeyforK"), "{out}");
    assert_refused(
        fields(13),
        &[
            "at most 12 `key` fields",
            "#[hollow(primary_key = \"a, b, ...\")]",
        ],
    );
}

/// The expansion borrows the fields, which a packed struct cannot lend
/// (E0793 inside the expansion): refused with the derive's own message.
#[test]
fn packed_structs_are_refused() {
    for input in [
        quote!(
            #[repr(packed)]
            struct P {
                a: i32,
            }
        ),
        quote!(
            #[repr(C, packed(2))]
            struct P {
                a: i32,
            }
        ),
    ] {
        assert_refused(input, &["`#[repr(packed)]`", "remove `packed`"]);
    }
    expand(quote!(
        #[repr(C)]
        struct P {
            a: i32,
        }
    ));
    expand(quote!(
        #[repr(align(8))]
        struct P {
            a: i32,
        }
    ));
}

/// Names reach the generated documentation as code spans no name can end:
/// a type name with a code fence and an HTML tag, a field name with a
/// backtick and a line break, render as text.
#[test]
fn names_in_generated_documentation_render_as_text() {
    let out = expand(quote! {
        #[hollow(name = "X```\n<img src=x onerror=alert(1)>")]
        struct S {
            #[hollow(key, name = "a`b\nc")]
            a: i32,
        }
    });
    for part in [
        // The handle.
        "Arecordof````X```\\\\n<imgsrc=xonerror=alert(1)>````readinplace",
        // The getter.
        "The``a`b\\\\nc``field:",
        // The typed key.
        "Thekeyof````X```\\\\n<imgsrc=xonerror=alert(1)>````'s",
    ] {
        assert!(out.contains(part), "missing {part}\nin {out}");
    }
    assert_eq!(crate::expand::doc_code("Movie"), "`Movie`");
    assert_eq!(crate::expand::doc_code("x`"), "`` x` ``");
}
