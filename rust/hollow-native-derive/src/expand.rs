// SPDX-License-Identifier: Apache-2.0

//! The expansion: the implementations of the runtime's traits and the
//! handle, for a validated [`Item`].
//!
//! The implementations go in a `const _: () = { ... };` block that imports
//! nothing but the runtime module, as `__model`, and names every other item
//! by its full path (`::core::result::Result`, ...), so that a user's
//! `type Result<T> = ...` or a type named `Inline` does not change what the
//! expansion means. Field types are the user's tokens, resolved where the
//! struct is.

use proc_macro2::{Span, TokenStream};
use quote::{quote, quote_spanned};
use syn::spanned::Spanned as _;
use syn::{Ident, Index, LitStr};

use crate::attr::PartOptions;
use crate::item::{EnumItem, FieldItem, Item, MappedField, StructItem};

/// Expands a validated item.
pub(crate) fn expand(item: &Item) -> TokenStream {
    match item {
        Item::Struct(s) => expand_struct(s),
        Item::Enum(e) => expand_enum(e),
    }
}

fn lit(s: &str) -> LitStr {
    LitStr::new(s, Span::call_site())
}

/// `text` as a Markdown code span, for generated documentation: whatever
/// a name holds (backticks, HTML, Markdown, line breaks) renders as the
/// literal text. Line breaks and other control characters are written as
/// escapes, so that the span stays on its line; the fence is longer than
/// any run of backticks in the text, and a text that starts or ends with a
/// backtick or a space is padded with a space on each side, which Markdown
/// strips. (The same rule as the generator's in `hollow_native::codegen`.)
pub(crate) fn doc_code(text: &str) -> String {
    let mut inner = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\n' => inner.push_str("\\n"),
            '\r' => inner.push_str("\\r"),
            '\t' => inner.push_str("\\t"),
            c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') => {
                inner.push_str(&format!("\\u{{{:x}}}", u32::from(c)));
            }
            c => inner.push(c),
        }
    }
    let longest = inner.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest + 1);
    let edges = [' ', '`'];
    let pad = if inner.is_empty() || inner.starts_with(edges) || inner.ends_with(edges) {
        " "
    } else {
        ""
    };
    format!("{fence}{pad}{inner}{pad}{fence}")
}

/// `Standard` or `Inline`, the mode a field's options select, spanned on
/// the field's type, so that a type the mode does not map is reported
/// there.
fn mode(field: &FieldItem, mapped: &MappedField) -> Ident {
    let span = field.ty.span();
    if mapped.inline {
        Ident::new("Inline", span)
    } else {
        Ident::new("Standard", span)
    }
}

/// The constant expression of a field's (or part's) options, with the
/// constants of its parts, which are emitted first under names that start
/// with `prefix`.
fn options_expr(options: &PartOptions, prefix: &str, consts: &mut Vec<TokenStream>) -> TokenStream {
    let mut expr = quote!(__model::FieldOptions::new());
    if let Some(name) = &options.type_name {
        let name = lit(&name.value);
        expr = quote!(#expr.with_type_name(#name));
    }
    if let Some(name) = &options.element_type_name {
        let name = lit(&name.value);
        expr = quote!(#expr.with_element_type_name(#name));
    }
    if let Some(name) = &options.key_type_name {
        let name = lit(&name.value);
        expr = quote!(#expr.with_key_type_name(#name));
    }
    if let Some(name) = &options.value_type_name {
        let name = lit(&name.value);
        expr = quote!(#expr.with_value_type_name(#name));
    }
    if let Some(paths) = &options.hash_key {
        let paths = paths.value.iter().map(|p| lit(p));
        expr = quote!(#expr.with_hash_key(&[#(#paths),*]));
    }
    if let Some(shards) = &options.shards {
        let shards = shards.value;
        expr = quote!(#expr.with_shards(#shards));
    }
    let parts = [
        (&options.element, "ELEMENT", quote!(with_element)),
        (&options.map_key, "KEY", quote!(with_map_key)),
        (&options.map_value, "VALUE", quote!(with_map_value)),
    ];
    for (part, suffix, method) in parts {
        if let Some(part) = part {
            let name = format!("{prefix}_{suffix}");
            let inner = options_expr(&part.value, &name, consts);
            let ident = Ident::new(&name, Span::call_site());
            consts.push(quote!(const #ident: __model::FieldOptions = #inner;));
            expr = quote!(#expr.#method(&#ident));
        }
    }
    expr
}

fn expand_struct(s: &StructItem) -> TokenStream {
    let StructItem {
        ident,
        vis,
        krate,
        handle,
        ..
    } = s;
    let type_name = lit(&s.type_name);
    let mapped: Vec<(&FieldItem, &MappedField)> = s
        .fields
        .iter()
        .filter_map(|f| f.mapped.as_ref().map(|m| (f, m)))
        .collect();

    // Each mapped field's type as the runtime sees it, spanned on the
    // field's type so that a type the mapping refuses is reported there.
    let field_as = |f: &FieldItem, m: &MappedField| {
        let ty = &f.ty;
        let mode = mode(f, m);
        quote_spanned!(ty.span()=> <#ty as __model::Field<__model::#mode>>)
    };

    // One check per field, spanned on its type, so that a type the field's
    // options do not map is reported on the field (the other errors it
    // causes point at the derive).
    let checks = mapped.iter().map(|(f, m)| {
        let field = field_as(f, m);
        let span = f.ty.span();
        quote_spanned!(span=> let _ = #field::describe;)
    });

    let views = mapped.iter().map(|(f, m)| {
        let field = field_as(f, m);
        let span = f.ty.span();
        quote_spanned!(span=> #field::View,)
    });

    let mut option_consts = Vec::new();
    let describes: Vec<TokenStream> = mapped
        .iter()
        .enumerate()
        .map(|(i, (f, m))| {
            let ty = &f.ty;
            let mode = mode(f, m);
            let name = lit(&m.name);
            let options = if m.options.is_empty() {
                quote!(&__model::FieldOptions::new())
            } else {
                let prefix = format!("__HOLLOW_FIELD_{i}");
                let expr = options_expr(&m.options, &prefix, &mut option_consts);
                let ident = Ident::new(&prefix, Span::call_site());
                option_consts.push(quote!(const #ident: __model::FieldOptions = #expr;));
                quote!(&#ident)
            };
            quote_spanned!(ty.span()=> object.field::<#ty, __model::#mode>(#name, #options)?;)
        })
        .collect();

    let mut object_options = quote!(__model::ObjectOptions::new());
    if !s.primary_key.is_empty() {
        let paths = s.primary_key.iter().map(|p| lit(p));
        object_options = quote!(#object_options.with_primary_key(&[#(#paths),*]));
    }
    if let Some(shards) = s.shards {
        object_options = quote!(#object_options.with_shards(#shards));
    }

    let writes = mapped.iter().enumerate().map(|(i, (f, m))| {
        let field = field_as(f, m);
        let fi = &f.ident;
        let span = f.ty.span();
        quote_spanned!(span=> #field::write(&self.#fi, &mut record.field(#i))?;)
    });

    let binds = mapped.iter().enumerate().map(|(i, (f, m))| {
        let ty = &f.ty;
        let mode = mode(f, m);
        quote!(object.field::<#ty, __model::#mode>(#i),)
    });

    // Getters are called by path (`Handle::field(value)`), never as
    // methods: a field named after a trait method a handle has (`clone`,
    // `fmt`, `into`, ...) would otherwise call that method.
    let owned = s.fields.iter().map(|f| {
        let fi = &f.ident;
        match &f.mapped {
            None => quote!(#fi: ::core::default::Default::default(),),
            Some(m) => {
                let field = field_as(f, m);
                let name = lit(&m.name);
                let span = f.ty.span();
                let read = quote_spanned!(span=> #field::read_owned(#handle::#fi(value)));
                quote! {
                    #fi: #read.map_err(|e| e.in_field(#type_name, #name))?,
                }
            }
        }
    });

    let getters = mapped.iter().enumerate().map(|(i, (f, m))| {
        let field = field_as(f, m);
        let fi = &f.ident;
        let pos = Index::from(i);
        let span = f.ty.span();
        let value = quote_spanned!(span=> #field::Value<'a>);
        let get = quote_spanned!(span=> #field::get);
        let doc = lit(&format!(
            "The {} field: `None` when it is null or the read state does not hold it.",
            doc_code(&m.name)
        ));
        // The field's own visibility: a private field's getter is private
        // to the module that defines the struct.
        let field_vis = &f.vis;
        quote! {
            #[doc = #doc]
            #[inline(always)]
            #field_vis fn #fi(self) -> ::core::option::Option<#value> {
                #get(&self.view.fields().#pos, self.view.record(self.at)?)
            }
        }
    });

    let debug_fields = mapped.iter().map(|(f, _)| {
        let fi = &f.ident;
        let label = lit(fi.to_string().trim_start_matches("r#"));
        quote!(.field(#label, &#handle::#fi(*this)))
    });

    let primary_key = if s.key_fields {
        let keys: Vec<TokenStream> = mapped
            .iter()
            .filter(|(_, m)| m.key)
            .map(|(f, _)| {
                let ty = &f.ty;
                quote_spanned!(ty.span()=> <#ty as __model::KeyField>::Key<'k>)
            })
            .collect();
        let key = if keys.len() == 1 {
            keys[0].clone()
        } else {
            quote!((#(#keys,)*))
        };
        let doc = lit(&format!(
            "The key of {}'s `key` fields.",
            doc_code(&s.type_name)
        ));
        quote! {
            #[doc = #doc]
            impl __model::PrimaryKey for #ident {
                type Key<'k> = #key;
            }
        }
    } else {
        TokenStream::new()
    };

    let handle_doc = lit(&format!(
        "A record of {} read in place, generated by `#[derive(Hollow)]` for [`{}`]: `Copy`, with one getter per field, each `None` when the field is null or the read state does not hold it.",
        doc_code(&s.type_name),
        ident
    ));
    let ordinal_doc = "The record's ordinal.";
    let located_doc = "The same record, located: a handle a reference gave holds an ordinal, and each getter locates the record; this one locates it once, for reads of several fields. Measured on a referenced struct of six fields, `read_owned` is 12% faster through it.";
    let read_owned_doc = lit(&format!(
        "Reads the record into an owned [`{ident}`] (Java's `HollowObjectMapper.readHollowRecord`)."
    ));
    let handle_name = lit(&handle.to_string());

    // `deprecated` is allowed on everything generated (as serde does): the
    // expansion names the struct and its fields, which a user may have
    // deprecated, and the warnings would point at the derive.
    quote! {
        #[doc = #handle_doc]
        #[allow(dead_code, non_camel_case_types, deprecated)]
        #vis struct #handle<'a> {
            view: &'a <#ident as #krate::model::HollowType>::TypeView,
            at: #krate::model::RecordAt<'a>,
        }

        impl ::core::clone::Clone for #handle<'_> {
            #[inline]
            fn clone(&self) -> Self {
                *self
            }
        }

        impl ::core::marker::Copy for #handle<'_> {}

        #[allow(deprecated)]
        const _: () = {
            use #krate::model as __model;

            const _: () = {
                #(#checks)*
            };

            impl __model::HollowType for #ident {
                type TypeView = __model::ObjectView<(#(#views)*)>;
                type Value<'a> = #handle<'a>;

                fn type_name() -> ::std::borrow::Cow<'static, str> {
                    ::std::borrow::Cow::Borrowed(#type_name)
                }

                fn describe(
                    cx: &mut __model::Describe<'_>,
                ) -> ::core::result::Result<(), __model::Error> {
                    const __HOLLOW_OBJECT: __model::ObjectOptions = #object_options;
                    #(#option_consts)*
                    let mut object = cx.object(&__HOLLOW_OBJECT);
                    #(#describes)*
                    object.finish()
                }

                fn add(
                    &self,
                    cx: &mut __model::AddContext<'_, '_>,
                ) -> ::core::result::Result<#krate::read::Ordinal, #krate::write::Error> {
                    let mut record = cx.object()?;
                    #(#writes)*
                    record.add()
                }

                fn bind(cx: &mut __model::BindContext<'_>) -> Self::TypeView {
                    let mut object = cx.object();
                    let fields = (#(#binds)*);
                    object.finish(fields)
                }

                fn populated_ordinals(
                    view: &Self::TypeView,
                ) -> ::core::option::Option<&#krate::read::OrdinalSet> {
                    view.populated_ordinals()
                }

                #[inline]
                fn get(
                    view: &Self::TypeView,
                    ordinal: #krate::read::Ordinal,
                ) -> ::core::option::Option<#handle<'_>> {
                    ::core::option::Option::Some(#handle { view, at: view.at(ordinal) })
                }

                #[inline]
                fn all(
                    view: &Self::TypeView,
                ) -> impl ::core::iter::Iterator<Item = #handle<'_>> + '_ {
                    ::core::iter::Iterator::map(view.all(), move |at| #handle { view, at })
                }

                fn read_owned(
                    value: #handle<'_>,
                ) -> ::core::result::Result<#ident, __model::Error> {
                    // Located once for all the fields read.
                    let value = #handle::located(value);
                    ::core::result::Result::Ok(#ident { #(#owned)* })
                }
            }

            impl __model::Field for #ident {
                type View = __model::RefView<<#ident as __model::HollowType>::TypeView>;
                type Value<'a> = #handle<'a>;

                fn describe(
                    cx: &mut __model::FieldDescribe<'_>,
                ) -> ::core::result::Result<(), __model::Error> {
                    cx.reference::<#ident>()
                }

                fn write(
                    &self,
                    out: &mut __model::FieldWriter<'_, '_>,
                ) -> ::core::result::Result<(), #krate::write::Error> {
                    out.set_reference(|cx| __model::HollowType::add(self, cx))
                }

                fn bind(cx: &mut __model::FieldBind<'_>) -> Self::View {
                    cx.reference::<#ident>()
                }

                #[inline]
                fn get<'a>(
                    view: &'a Self::View,
                    record: #krate::read::ObjectRecord<'a>,
                ) -> ::core::option::Option<#handle<'a>> {
                    view.get::<#ident>(record)
                }

                fn read_owned(
                    value: ::core::option::Option<#handle<'_>>,
                ) -> ::core::result::Result<#ident, __model::Error> {
                    __model::HollowType::read_owned(
                        value.ok_or(__model::Error::Null)?,
                    )
                }
            }

            #primary_key

            #[allow(dead_code)]
            impl<'a> #handle<'a> {
                #[doc = #ordinal_doc]
                #[inline]
                #vis fn ordinal(self) -> #krate::read::Ordinal {
                    self.at.ordinal()
                }

                #[doc = #located_doc]
                #[inline]
                #vis fn located(self) -> Self {
                    #handle { view: self.view, at: self.view.locate(self.at) }
                }

                #(#getters)*

                #[doc = #read_owned_doc]
                #vis fn read_owned(self) -> ::core::result::Result<#ident, __model::Error> {
                    <#ident as __model::HollowType>::read_owned(self)
                }
            }

            impl ::core::fmt::Debug for #handle<'_> {
                fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                    // Located once for all the fields read.
                    let this = &#handle::located(*self);
                    f.debug_struct(#handle_name)
                        .field("ordinal", &self.at.ordinal())
                        #(#debug_fields)*
                        .finish()
                }
            }
        };
    }
}

fn expand_enum(e: &EnumItem) -> TokenStream {
    let EnumItem { ident, krate, .. } = e;
    let type_name = lit(&e.type_name);
    let all_names = e.variants.iter().map(|(_, name)| lit(name));
    let names = e.variants.iter().map(|(v, name)| {
        let name = lit(name);
        quote!(#ident::#v => #name,)
    });
    let from_indexes = e
        .variants
        .iter()
        .enumerate()
        .map(|(i, (v, _))| quote!(#i => ::core::option::Option::Some(#ident::#v),));
    let name_body = if e.variants.is_empty() {
        quote!(match *self {})
    } else {
        quote!(match self { #(#names)* })
    };
    quote! {
        #[allow(deprecated)]
        const _: () = {
            use #krate::model as __model;

            impl __model::HollowType for #ident {
                type TypeView = __model::EnumView;
                type Value<'a> = __model::EnumRef<'a, #ident>;

                fn type_name() -> ::std::borrow::Cow<'static, str> {
                    ::std::borrow::Cow::Borrowed(#type_name)
                }

                fn describe(
                    cx: &mut __model::Describe<'_>,
                ) -> ::core::result::Result<(), __model::Error> {
                    cx.one_field("_name", #krate::schema::FieldType::String)
                }

                fn add(
                    &self,
                    cx: &mut __model::AddContext<'_, '_>,
                ) -> ::core::result::Result<#krate::read::Ordinal, #krate::write::Error> {
                    let mut record = cx.object()?;
                    record
                        .field(0)
                        .set_str(<#ident as __model::HollowEnum>::name(self));
                    record.add()
                }

                fn bind(cx: &mut __model::BindContext<'_>) -> __model::EnumView {
                    cx.enumeration::<#ident>()
                }

                fn populated_ordinals(
                    view: &__model::EnumView,
                ) -> ::core::option::Option<&#krate::read::OrdinalSet> {
                    view.populated_ordinals()
                }

                #[inline]
                fn get(
                    view: &__model::EnumView,
                    ordinal: #krate::read::Ordinal,
                ) -> ::core::option::Option<__model::EnumRef<'_, #ident>> {
                    ::core::option::Option::Some(__model::EnumRef::new(view, ordinal))
                }

                fn read_owned(
                    value: __model::EnumRef<'_, #ident>,
                ) -> ::core::result::Result<#ident, __model::Error> {
                    value.read_owned()
                }
            }

            impl __model::HollowEnum for #ident {
                const NAMES: &'static [&'static str] = &[#(#all_names),*];

                fn from_index(index: usize) -> ::core::option::Option<#ident> {
                    match index {
                        #(#from_indexes)*
                        _ => ::core::option::Option::None,
                    }
                }

                fn name(&self) -> &'static str {
                    #name_body
                }
            }

            impl __model::Field for #ident {
                type View = __model::RefView<__model::EnumView>;
                type Value<'a> = __model::EnumRef<'a, #ident>;

                fn describe(
                    cx: &mut __model::FieldDescribe<'_>,
                ) -> ::core::result::Result<(), __model::Error> {
                    cx.reference::<#ident>()
                }

                fn write(
                    &self,
                    out: &mut __model::FieldWriter<'_, '_>,
                ) -> ::core::result::Result<(), #krate::write::Error> {
                    out.set_reference(|cx| __model::HollowType::add(self, cx))
                }

                fn bind(cx: &mut __model::FieldBind<'_>) -> Self::View {
                    cx.reference::<#ident>()
                }

                #[inline]
                fn get<'a>(
                    view: &'a Self::View,
                    record: #krate::read::ObjectRecord<'a>,
                ) -> ::core::option::Option<__model::EnumRef<'a, #ident>> {
                    view.get::<#ident>(record)
                }

                fn read_owned(
                    value: ::core::option::Option<__model::EnumRef<'_, #ident>>,
                ) -> ::core::result::Result<#ident, __model::Error> {
                    __model::HollowType::read_owned(value.ok_or(__model::Error::Null)?)
                }
            }

            impl __model::KeyField for #ident {
                type Key<'k> = &'k str;
            }
        };
    }
}
