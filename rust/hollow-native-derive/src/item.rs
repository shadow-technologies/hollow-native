// SPDX-License-Identifier: Apache-2.0

//! The derive input as a small model: a struct with its fields and options,
//! or an enum with its variants, validated. Everything the expansion needs
//! is decided here, so that every error the derive reports comes from this
//! module, spanned on what is wrong.

use std::collections::HashMap;

use proc_macro2::Span;
use syn::spanned::Spanned as _;
use syn::{
    Data, DeriveInput, Error, Fields, GenericArgument, Ident, Path, PathArguments, Result, Type,
    Visibility,
};

use crate::attr::{self, PartOptions, Site};

/// A validated derive input.
pub(crate) enum Item {
    Struct(StructItem),
    Enum(EnumItem),
}

/// A struct with named fields.
pub(crate) struct StructItem {
    pub(crate) ident: Ident,
    pub(crate) vis: Visibility,
    /// The path of the runtime crate (`::hollow_native` by default).
    pub(crate) krate: Path,
    /// The Hollow type name.
    pub(crate) type_name: String,
    pub(crate) handle: Ident,
    /// The primary key's field paths, in key order: the `key` fields' names
    /// or the `primary_key` option.
    pub(crate) primary_key: Vec<String>,
    /// Whether the key is made of `key` fields (the struct then gets a
    /// typed `PrimaryKey`).
    pub(crate) key_fields: bool,
    pub(crate) shards: Option<u32>,
    /// Every field, skipped ones included, in declaration order.
    pub(crate) fields: Vec<FieldItem>,
}

/// A field of a struct.
pub(crate) struct FieldItem {
    pub(crate) ident: Ident,
    /// The field's visibility, which its getter takes.
    pub(crate) vis: Visibility,
    pub(crate) ty: Type,
    /// `None` for a `skip` field, which is not mapped.
    pub(crate) mapped: Option<MappedField>,
}

/// A field that is mapped (not `skip`).
pub(crate) struct MappedField {
    /// The Hollow field name.
    pub(crate) name: String,
    pub(crate) key: bool,
    pub(crate) inline: bool,
    pub(crate) options: PartOptions,
}

/// A fieldless enum.
pub(crate) struct EnumItem {
    pub(crate) ident: Ident,
    pub(crate) krate: Path,
    pub(crate) type_name: String,
    /// Each variant and the `_name` it is written as.
    pub(crate) variants: Vec<(Ident, String)>,
}

impl Item {
    /// Validates a derive input.
    pub(crate) fn parse(input: &DeriveInput) -> Result<Item> {
        if !input.generics.params.is_empty() || input.generics.where_clause.is_some() {
            return Err(Error::new_spanned(
                &input.generics,
                "#[derive(Hollow)] does not apply to a type with generic parameters or lifetimes: a Hollow type has one schema, so derive it on each concrete type (a collection of `T` is `Vec<T>`, `SetOf<T>` or `MapOf<K, V>` in a field)",
            ));
        }
        match &input.data {
            Data::Struct(data) => match &data.fields {
                Fields::Named(fields) => {
                    Ok(Item::Struct(parse_struct(input, fields.named.iter())?))
                }
                Fields::Unnamed(_) => Err(Error::new_spanned(
                    &input.ident,
                    "#[derive(Hollow)] does not apply to a tuple struct: Hollow fields have names, so give the struct named fields (`struct Id { value: i64 }`)",
                )),
                Fields::Unit => Err(Error::new_spanned(
                    &input.ident,
                    "#[derive(Hollow)] does not apply to a unit struct: it has no fields to map; declare it with braces (`struct Empty {}`) for an object type without fields",
                )),
            },
            Data::Enum(data) => Ok(Item::Enum(parse_enum(input, data)?)),
            Data::Union(data) => Err(Error::new(
                data.union_token.span,
                "#[derive(Hollow)] does not apply to a union: derive it on a struct with named fields or a fieldless enum",
            )),
        }
    }
}

/// The default runtime path.
fn default_crate() -> Path {
    syn::parse_quote!(::hollow_native)
}

fn parse_struct<'f>(
    input: &DeriveInput,
    fields: impl Iterator<Item = &'f syn::Field>,
) -> Result<StructItem> {
    let options = attr::parse(&input.attrs, Site::Struct)?;
    let ident = input.ident.clone();
    if let Some(span) = packed(&input.attrs) {
        return Err(Error::new(
            span,
            "#[derive(Hollow)] does not apply to a `#[repr(packed)]` struct: the generated code borrows its fields, which a packed struct cannot lend (error E0793); remove `packed`",
        ));
    }
    let handle = match options.handle {
        Some(h) => {
            if h.value == ident {
                return Err(Error::new(
                    h.span,
                    "`handle` must differ from the struct's own name: the handle is a second type",
                ));
            }
            h.value
        }
        None => Ident::new(&format!("{}Ref", ident.unraw_string()), ident.span()),
    };
    let mut items = Vec::new();
    let mut names: HashMap<String, Span> = HashMap::new();
    let mut key_span = None;
    let mut key_count = 0;
    for field in fields {
        let field_ident = field.ident.clone().expect("named fields have identifiers");
        let item = parse_field(field, field_ident, &ident)?;
        if let Some(mapped) = &item.mapped {
            if let Some(first) = names.insert(mapped.name.clone(), item.ident.span()) {
                let mut err = Error::new(
                    item.ident.span(),
                    format!(
                        "two fields map to the Hollow field `{}`; give one another name with `#[hollow(name = \"...\")]`",
                        mapped.name
                    ),
                );
                err.combine(Error::new(first, "the first field named so"));
                return Err(err);
            }
            if mapped.key {
                key_count += 1;
                if key_count > MAX_KEY_FIELDS {
                    return Err(Error::new(
                        item.ident.span(),
                        format!(
                            "a typed primary key has at most {MAX_KEY_FIELDS} `key` fields (its key is a tuple of their key forms); declare a longer key with `#[hollow(primary_key = \"a, b, ...\")]` on the struct instead, whose indexes take dynamically typed keys"
                        ),
                    ));
                }
                key_span.get_or_insert(item.ident.span());
            }
        }
        items.push(item);
    }
    let (primary_key, key_fields) = match (&options.primary_key, key_span) {
        (Some(pk), Some(span)) => {
            let mut err = Error::new(
                span,
                "`key` on a field and `primary_key` on the struct both declare the primary key; use one of them",
            );
            err.combine(Error::new(pk.span, "the struct's `primary_key`"));
            return Err(err);
        }
        (Some(pk), None) => (pk.value.clone(), false),
        (None, Some(_)) => (
            items
                .iter()
                .filter_map(|f| f.mapped.as_ref().filter(|m| m.key).map(|m| m.name.clone()))
                .collect(),
            true,
        ),
        (None, None) => (Vec::new(), false),
    };
    Ok(StructItem {
        type_name: options
            .name
            .map_or_else(|| ident.unraw_string(), |n| n.value),
        krate: options.krate.map_or_else(default_crate, |k| k.value),
        vis: input.vis.clone(),
        ident,
        handle,
        primary_key,
        key_fields,
        shards: options.shards.map(|s| s.value),
        fields: items,
    })
}

/// The most `key` fields a struct has: the arity of the largest tuple that
/// implements `hollow_native::read::Key`.
const MAX_KEY_FIELDS: usize = 12;

/// The span of `packed` in a `#[repr(...)]` attribute, if there is one.
fn packed(attrs: &[syn::Attribute]) -> Option<Span> {
    let mut found = None;
    for attr in attrs.iter().filter(|a| a.path().is_ident("repr")) {
        // A malformed `repr` is the compiler's to report.
        let _ = attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("packed") {
                found.get_or_insert(meta.path.span());
            }
            if meta.input.peek(syn::token::Paren) {
                let _content;
                syn::parenthesized!(_content in meta.input);
            }
            Ok(())
        });
    }
    found
}

/// The methods of a handle, which no field can be named.
const HANDLE_METHODS: [&str; 3] = ["ordinal", "located", "read_owned"];

fn parse_field(field: &syn::Field, ident: Ident, owner: &Ident) -> Result<FieldItem> {
    let options = attr::parse(&field.attrs, Site::Field)?;
    if let Some(skip) = options.skip {
        let others = [
            options.name.as_ref().map(|o| o.span),
            options.key,
            options.inline,
            options.parts.first_span(),
            options.parts.shards.as_ref().map(|o| o.span),
        ];
        if let Some(span) = others.into_iter().flatten().next() {
            let mut err = Error::new(
                span,
                "a `skip` field is not mapped, so it takes no other option",
            );
            err.combine(Error::new(skip, "the field is skipped here"));
            return Err(err);
        }
        return Ok(FieldItem {
            ident,
            vis: field.vis.clone(),
            ty: field.ty.clone(),
            mapped: None,
        });
    }
    if let Some(inline) = options.inline {
        if let Some(span) = options.parts.first_span() {
            let mut err = Error::new(
                span,
                "this option names or shapes a referenced type, and an `inline` field is stored in the record; remove one of them",
            );
            err.combine(Error::new(inline, "the field is `inline` here"));
            return Err(err);
        }
    }
    let plain = ident.unraw_string();
    if HANDLE_METHODS.contains(&plain.as_str()) {
        return Err(Error::new(
            ident.span(),
            format!(
                "a field cannot be named `{plain}`: the generated handle has a method `{plain}()`; rename the Rust field and keep the Hollow name with `#[hollow(name = \"{plain}\")]`"
            ),
        ));
    }
    if let Some(span) = self_reference(&field.ty, owner) {
        return Err(Error::new(
            span,
            format!(
                "`{owner}` refers to itself: Hollow data models have no circular references (a self-referential type would not compile either: its bound view would contain itself); store the related records' keys instead, or mark the field `#[hollow(skip)]`"
            ),
        ));
    }
    let name = options
        .name
        .map_or_else(|| lower_camel_case(&plain), |n| n.value);
    Ok(FieldItem {
        ident,
        vis: field.vis.clone(),
        ty: field.ty.clone(),
        mapped: Some(MappedField {
            name,
            key: options.key.is_some(),
            inline: options.inline.is_some(),
            options: options.parts,
        }),
    })
}

fn parse_enum(input: &DeriveInput, data: &syn::DataEnum) -> Result<EnumItem> {
    let options = attr::parse(&input.attrs, Site::Enum)?;
    let mut variants = Vec::with_capacity(data.variants.len());
    let mut names: HashMap<String, Span> = HashMap::new();
    for variant in &data.variants {
        if !matches!(variant.fields, Fields::Unit) {
            return Err(Error::new_spanned(
                &variant.fields,
                "#[derive(Hollow)] maps an enum as Java maps an `enum`, by the variant's name alone: its variants cannot have fields",
            ));
        }
        let vo = attr::parse(&variant.attrs, Site::Variant)?;
        let name = vo
            .name
            .map_or_else(|| variant.ident.unraw_string(), |n| n.value);
        if let Some(first) = names.insert(name.clone(), variant.ident.span()) {
            let mut err = Error::new(
                variant.ident.span(),
                format!(
                    "two variants are written as `{name}`; give one another `#[hollow(name = \"...\")]`"
                ),
            );
            err.combine(Error::new(first, "the first variant named so"));
            return Err(err);
        }
        variants.push((variant.ident.clone(), name));
    }
    Ok(EnumItem {
        type_name: options
            .name
            .map_or_else(|| input.ident.unraw_string(), |n| n.value),
        krate: options.krate.map_or_else(default_crate, |k| k.value),
        ident: input.ident.clone(),
        variants,
    })
}

/// Where `ty` names the struct `owner` itself (`Self`, or `owner` as a
/// single-segment path), at any depth of generic arguments, references,
/// arrays, slices and tuples: the span to report, or `None`.
fn self_reference(ty: &Type, owner: &Ident) -> Option<Span> {
    match ty {
        Type::Path(p) => {
            if p.qself.is_none() {
                let segments = &p.path.segments;
                let first = segments.first()?;
                if first.ident == "Self"
                    || (segments.len() == 1
                        && p.path.leading_colon.is_none()
                        && first.ident == *owner)
                {
                    return Some(p.span());
                }
            }
            p.path
                .segments
                .iter()
                .find_map(|segment| match &segment.arguments {
                    PathArguments::AngleBracketed(args) => {
                        args.args.iter().find_map(|arg| match arg {
                            GenericArgument::Type(t) => self_reference(t, owner),
                            _ => None,
                        })
                    }
                    _ => None,
                })
        }
        Type::Reference(r) => self_reference(&r.elem, owner),
        Type::Array(a) => self_reference(&a.elem, owner),
        Type::Slice(s) => self_reference(&s.elem, owner),
        Type::Paren(p) => self_reference(&p.elem, owner),
        Type::Group(g) => self_reference(&g.elem, owner),
        Type::Tuple(t) => t.elems.iter().find_map(|e| self_reference(e, owner)),
        _ => None,
    }
}

/// A field's default Hollow name: its Rust name (without `r#`) in lower
/// camel case, Java's convention. Leading underscores are kept, the rest is
/// split at underscores, empty parts are dropped, and every part after the
/// first starts with its first character in upper case (`crew_by_name` is
/// `crewByName`, `_name` stays `_name`, `type_` is `type`).
pub(crate) fn lower_camel_case(name: &str) -> String {
    let rest = name.trim_start_matches('_');
    let mut out = name[..name.len() - rest.len()].to_owned();
    for (i, part) in rest.split('_').filter(|p| !p.is_empty()).enumerate() {
        if i == 0 {
            out.push_str(part);
            continue;
        }
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            out.extend(first.to_uppercase());
            out.push_str(chars.as_str());
        }
    }
    out
}

/// An identifier as written, without the `r#` of a raw identifier.
trait UnrawString {
    fn unraw_string(&self) -> String;
}

impl UnrawString for Ident {
    fn unraw_string(&self) -> String {
        let s = self.to_string();
        match s.strip_prefix("r#") {
            Some(rest) => rest.to_owned(),
            None => s,
        }
    }
}
