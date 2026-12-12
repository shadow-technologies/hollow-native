// SPDX-License-Identifier: Apache-2.0

//! Parsing `#[hollow(...)]` attributes into the options of a struct, a
//! field, a collection part, an enum or a variant, refusing what the
//! grammar does not allow where it is written (an unknown option, one given
//! twice, one that belongs elsewhere, a value of the wrong form).

use proc_macro2::Span;
use syn::meta::ParseNestedMeta;
use syn::punctuated::Punctuated;
use syn::{Attribute, Error, LitInt, LitStr, Path, Result, Token};

/// Where options are written: selects the options allowed and the message
/// that lists them.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Site {
    Struct,
    Field,
    /// `element(...)`, `map_key(...)` or `map_value(...)` of a field.
    Part,
    Enum,
    Variant,
}

impl Site {
    /// What the options are written on, for messages.
    fn describe(self) -> &'static str {
        match self {
            Site::Struct => "a struct",
            Site::Field => "a field",
            Site::Part => "a collection part (`element(...)`, `map_key(...)`, `map_value(...)`)",
            Site::Enum => "an enum",
            Site::Variant => "an enum variant",
        }
    }

    /// The options allowed, for messages.
    fn allowed(self) -> &'static str {
        match self {
            Site::Struct => "`name`, `primary_key`, `shards`, `handle` and `crate`",
            Site::Field => {
                "`name`, `key`, `inline`, `type_name`, `element_type_name`, `key_type_name`, `value_type_name`, `hash_key`, `shards`, `element(...)`, `map_key(...)`, `map_value(...)` and `skip`"
            }
            Site::Part => {
                "`type_name`, `element_type_name`, `key_type_name`, `value_type_name`, `hash_key`, `shards`, `element(...)`, `map_key(...)` and `map_value(...)`"
            }
            Site::Enum => "`name` and `crate`",
            Site::Variant => "`name`",
        }
    }

    fn allows(self, option: &str) -> bool {
        const PART: &[&str] = &[
            "type_name",
            "element_type_name",
            "key_type_name",
            "value_type_name",
            "hash_key",
            "shards",
            "element",
            "map_key",
            "map_value",
        ];
        match self {
            Site::Struct => matches!(
                option,
                "name" | "primary_key" | "shards" | "handle" | "crate"
            ),
            Site::Field => {
                matches!(option, "name" | "key" | "inline" | "skip") || PART.contains(&option)
            }
            Site::Part => PART.contains(&option),
            Site::Enum => matches!(option, "name" | "crate"),
            Site::Variant => option == "name",
        }
    }
}

/// A value with the span of the option that gave it.
#[derive(Clone)]
pub(crate) struct Spanned<T> {
    pub(crate) value: T,
    pub(crate) span: Span,
}

/// Every option, as parsed; which ones may be set depends on the [`Site`].
#[derive(Clone, Default)]
pub(crate) struct Options {
    pub(crate) name: Option<Spanned<String>>,
    pub(crate) primary_key: Option<Spanned<Vec<String>>>,
    pub(crate) shards: Option<Spanned<u32>>,
    pub(crate) handle: Option<Spanned<syn::Ident>>,
    pub(crate) krate: Option<Spanned<Path>>,
    pub(crate) key: Option<Span>,
    pub(crate) inline: Option<Span>,
    pub(crate) skip: Option<Span>,
    pub(crate) parts: PartOptions,
}

/// The options that shape the type a field (or a collection part)
/// references: what the runtime's `FieldOptions` holds.
#[derive(Clone, Default)]
pub(crate) struct PartOptions {
    pub(crate) type_name: Option<Spanned<String>>,
    pub(crate) element_type_name: Option<Spanned<String>>,
    pub(crate) key_type_name: Option<Spanned<String>>,
    pub(crate) value_type_name: Option<Spanned<String>>,
    pub(crate) hash_key: Option<Spanned<Vec<String>>>,
    pub(crate) shards: Option<Spanned<u32>>,
    pub(crate) element: Option<Spanned<Box<PartOptions>>>,
    pub(crate) map_key: Option<Spanned<Box<PartOptions>>>,
    pub(crate) map_value: Option<Spanned<Box<PartOptions>>>,
}

impl PartOptions {
    /// The span of the first option that applies to a referenced type only
    /// (all of them), for the error of combining one with `inline`.
    pub(crate) fn first_span(&self) -> Option<Span> {
        [
            self.type_name.as_ref().map(|o| o.span),
            self.element_type_name.as_ref().map(|o| o.span),
            self.key_type_name.as_ref().map(|o| o.span),
            self.value_type_name.as_ref().map(|o| o.span),
            self.hash_key.as_ref().map(|o| o.span),
            self.element.as_ref().map(|o| o.span),
            self.map_key.as_ref().map(|o| o.span),
            self.map_value.as_ref().map(|o| o.span),
        ]
        .into_iter()
        .flatten()
        .next()
    }

    /// Whether no option is set.
    pub(crate) fn is_empty(&self) -> bool {
        self.first_span().is_none() && self.shards.is_none()
    }
}

/// Parses the `#[hollow(...)]` attributes among `attrs`, in order, as
/// options of `site`.
pub(crate) fn parse(attrs: &[Attribute], site: Site) -> Result<Options> {
    let mut options = Options::default();
    for attr in attrs {
        if !attr.path().is_ident("hollow") {
            continue;
        }
        if let syn::Meta::Path(_) = attr.meta {
            return Err(Error::new_spanned(
                attr,
                "write the options in parentheses: `#[hollow(name = \"...\")]`",
            ));
        }
        attr.parse_nested_meta(|meta| option(&mut options, &meta, site))?;
    }
    Ok(options)
}

/// The name of an option path, or an error for a path that is not a single
/// identifier.
fn option_name(meta: &ParseNestedMeta<'_>, site: Site) -> Result<String> {
    match meta.path.get_ident() {
        Some(ident) => Ok(ident.to_string()),
        None => Err(meta.error(format!(
            "unknown option; the options of {} are {}",
            site.describe(),
            site.allowed()
        ))),
    }
}

/// Parses one option into `options`.
fn option(options: &mut Options, meta: &ParseNestedMeta<'_>, site: Site) -> Result<()> {
    let name = option_name(meta, site)?;
    let span = meta
        .path
        .get_ident()
        .map_or_else(Span::call_site, |i| i.span());
    if !site.allows(&name) {
        return Err(meta.error(misplaced(&name, site)));
    }
    match name.as_str() {
        "name" => set(&mut options.name, meta, &name, |m| non_empty_str(m, "name"))?,
        "primary_key" => set(&mut options.primary_key, meta, &name, |m| {
            let paths = paths(m)?;
            if paths.is_empty() {
                return Err(m.error(
                    "`primary_key` needs at least one field path: `primary_key = \"id\"`; a struct without a primary key leaves the option out",
                ));
            }
            Ok(paths)
        })?,
        "handle" => set(&mut options.handle, meta, &name, |m| {
            let lit: LitStr = m.value()?.parse()?;
            lit.parse::<syn::Ident>().map_err(|_| {
                Error::new(
                    lit.span(),
                    "`handle` names the generated handle type: an identifier such as `handle = \"MovieHandle\"`",
                )
            })
        })?,
        "crate" => set(&mut options.krate, meta, &name, |m| {
            let lit: LitStr = m.value()?.parse()?;
            lit.parse::<Path>().map_err(|_| {
                Error::new(
                    lit.span(),
                    "`crate` is the path of `hollow_native` in the expansion, such as `crate = \"::my_crate::hollow\"`",
                )
            })
        })?,
        "key" => flag(&mut options.key, meta, &name, span)?,
        "inline" => flag(&mut options.inline, meta, &name, span)?,
        "skip" => flag(&mut options.skip, meta, &name, span)?,
        "shards" if site == Site::Struct => set(&mut options.shards, meta, &name, shards)?,
        _ => part_option(&mut options.parts, meta, &name)?,
    }
    Ok(())
}

/// Parses an option of the type a field or part references.
fn part_option(parts: &mut PartOptions, meta: &ParseNestedMeta<'_>, name: &str) -> Result<()> {
    match name {
        "type_name" => set(&mut parts.type_name, meta, name, |m| non_empty_str(m, name)),
        "element_type_name" => set(&mut parts.element_type_name, meta, name, |m| {
            non_empty_str(m, name)
        }),
        "key_type_name" => set(&mut parts.key_type_name, meta, name, |m| {
            non_empty_str(m, name)
        }),
        "value_type_name" => set(&mut parts.value_type_name, meta, name, |m| {
            non_empty_str(m, name)
        }),
        "hash_key" => set(&mut parts.hash_key, meta, name, paths),
        "shards" => set(&mut parts.shards, meta, name, shards),
        "element" => set(&mut parts.element, meta, name, nested),
        "map_key" => set(&mut parts.map_key, meta, name, nested),
        "map_value" => set(&mut parts.map_value, meta, name, nested),
        _ => unreachable!("Site::allows admitted an option part_option does not know: {name}"),
    }
}

/// The message of an option written where it does not apply.
fn misplaced(name: &str, site: Site) -> String {
    let known = [
        Site::Struct,
        Site::Field,
        Site::Part,
        Site::Enum,
        Site::Variant,
    ]
    .into_iter()
    .any(|s| s.allows(name));
    if !known {
        return format!(
            "unknown option `{name}`; the options of {} are {}",
            site.describe(),
            site.allowed()
        );
    }
    let hint = match (name, site) {
        ("key", Site::Struct) => {
            "; mark the key fields with `#[hollow(key)]`, or give the key as field paths with `primary_key = \"...\"`"
        }
        ("primary_key", Site::Field) => {
            "; a field is part of the primary key with `#[hollow(key)]`"
        }
        ("type_name", Site::Struct | Site::Enum) => "; a type is named with `name = \"...\"`",
        (_, Site::Part) => {
            "; a collection part takes the options of the type it is, not those of a field"
        }
        _ => "",
    };
    format!(
        "`{name}` does not apply to {}; the options of {} are {}{hint}",
        site.describe(),
        site.describe(),
        site.allowed()
    )
}

/// Sets an option given at most once, from its value parsed by `parse`.
fn set<T>(
    slot: &mut Option<Spanned<T>>,
    meta: &ParseNestedMeta<'_>,
    name: &str,
    parse: impl FnOnce(&ParseNestedMeta<'_>) -> Result<T>,
) -> Result<()> {
    if slot.is_some() {
        return Err(meta.error(format!("`{name}` is given twice")));
    }
    let span = meta
        .path
        .get_ident()
        .map_or_else(Span::call_site, |i| i.span());
    let value = parse(meta)?;
    *slot = Some(Spanned { value, span });
    Ok(())
}

/// Sets a flag (an option without a value) given at most once.
fn flag(slot: &mut Option<Span>, meta: &ParseNestedMeta<'_>, name: &str, span: Span) -> Result<()> {
    if slot.is_some() {
        return Err(meta.error(format!("`{name}` is given twice")));
    }
    if !meta.input.is_empty() && !meta.input.peek(Token![,]) {
        return Err(meta.error(format!("`{name}` takes no value: write `{name}` alone")));
    }
    *slot = Some(span);
    Ok(())
}

/// A string value that is not empty.
fn non_empty_str(meta: &ParseNestedMeta<'_>, name: &str) -> Result<String> {
    let lit = string(meta, name)?;
    if lit.value().is_empty() {
        return Err(Error::new(lit.span(), format!("`{name}` cannot be empty")));
    }
    Ok(lit.value())
}

/// A string literal value.
fn string(meta: &ParseNestedMeta<'_>, name: &str) -> Result<LitStr> {
    let input = meta
        .value()
        .map_err(|_| meta.error(format!("`{name}` takes a string: `{name} = \"...\"`")))?;
    input.parse::<LitStr>().map_err(|e| {
        Error::new(
            e.span(),
            format!("`{name}` takes a string: `{name} = \"...\"`"),
        )
    })
}

/// Field paths: `"a, b.c"` (split at commas, each trimmed) or
/// `["a", "b.c"]` (each taken as written, for names that hold a comma or
/// spaces). An empty string or list is no path.
fn paths(meta: &ParseNestedMeta<'_>) -> Result<Vec<String>> {
    let name = meta
        .path
        .get_ident()
        .map(ToString::to_string)
        .unwrap_or_default();
    let form =
        format!("`{name}` takes field paths: `{name} = \"a, b.c\"` or `{name} = [\"a\", \"b.c\"]`");
    let input = meta.value().map_err(|_| meta.error(&form))?;
    if input.peek(syn::token::Bracket) {
        let content;
        syn::bracketed!(content in input);
        let list = Punctuated::<LitStr, Token![,]>::parse_terminated(&content)
            .map_err(|e| Error::new(e.span(), &form))?;
        let mut out = Vec::with_capacity(list.len());
        for lit in list {
            if lit.value().is_empty() {
                return Err(Error::new(lit.span(), "a field path cannot be empty"));
            }
            out.push(lit.value());
        }
        return Ok(out);
    }
    let lit: LitStr = input.parse().map_err(|e| Error::new(e.span(), &form))?;
    let text = lit.value();
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    text.split(',')
        .map(|path| {
            let path = path.trim();
            if path.is_empty() {
                Err(Error::new(
                    lit.span(),
                    "a field path cannot be empty: separate the paths with single commas",
                ))
            } else {
                Ok(path.to_owned())
            }
        })
        .collect()
}

/// A shard count: a positive power of two.
fn shards(meta: &ParseNestedMeta<'_>) -> Result<u32> {
    let form = "`shards` takes a positive power of two: `shards = 4`";
    let input = meta.value().map_err(|_| meta.error(form))?;
    let lit: LitInt = input.parse().map_err(|e| Error::new(e.span(), form))?;
    let n: u32 = lit
        .base10_parse()
        .map_err(|_| Error::new(lit.span(), form))?;
    if !n.is_power_of_two() {
        return Err(Error::new(
            lit.span(),
            format!(
                "`shards = {n}` is not a power of two; Hollow shards a type into 1, 2, 4, 8, ... shards"
            ),
        ));
    }
    Ok(n)
}

/// The options of a collection part, in parentheses.
fn nested(meta: &ParseNestedMeta<'_>) -> Result<Box<PartOptions>> {
    let name = meta
        .path
        .get_ident()
        .map(ToString::to_string)
        .unwrap_or_default();
    if !meta.input.peek(syn::token::Paren) {
        return Err(meta.error(format!(
            "`{name}` takes the options of the part in parentheses: `{name}(type_name = \"...\", hash_key = \"...\")`"
        )));
    }
    let mut options = Options::default();
    meta.parse_nested_meta(|inner| option(&mut options, &inner, Site::Part))?;
    Ok(Box::new(options.parts))
}
