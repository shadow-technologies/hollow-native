// SPDX-License-Identifier: Apache-2.0

//! Type filters: which types and fields a state keeps.

/// Which types, and which fields of object types, a state keeps: Java's
/// `TypeFilter` with the rules of its builder.
///
/// A filter is a list of rules, applied in the order they are added; for
/// each type, and each field, the last rule that matches decides whether
/// it is kept. [`TypeFilter::new`] starts with a filter that keeps
/// everything (Java's `TypeFilter.newTypeFilter()`), and each method adds
/// a rule and returns the filter, so that rules chain; there is no build
/// step. Give the filter to [`ReadOptions::filter`](super::ReadOptions::filter):
/// it applies when a snapshot is read, and to every delta applied to the
/// states derived from it.
///
/// A *recursive* rule also applies to every type the matched type (or
/// field) refers to, transitively: the referenced types of object fields,
/// the elements of lists and sets, the keys and values of maps. Recursive
/// rules are expanded over the schemas of the snapshot being read.
///
/// ```no_run
/// use hollow_native::read::TypeFilter;
///
/// // Movies only: not the set of actors, nor the actors.
/// let movies_only = TypeFilter::new().exclude_field_recursive("Movie", "actors");
///
/// // Nothing but Actor and what it references.
/// let actors_only = TypeFilter::new().exclude_all().include_recursive("Actor");
/// ```
///
/// # Excluded fields stay in the schema
///
/// As in Java, excluding a field of a type that stays loaded does not
/// remove the field: a field is kept when its type or the field is
/// included, so [`exclude_field`](TypeFilter::exclude_field) only takes
/// effect on a type that no type-level rule includes. In the first example
/// above, `Movie` keeps its `actors` reference and only the referenced
/// types are gone: the reference reads as set, and leads to a type the
/// state does not hold. Code that runs on a filtered state must not read
/// what it filtered out, since it cannot tell "filtered out" from "empty".
/// To keep some fields of a type, exclude the type and include those
/// fields.
///
/// A rule naming a type or field the data model does not have matches
/// nothing; an empty name is such a name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TypeFilter {
    rules: Vec<Rule>,
}

/// One rule of a [`TypeFilter`]. Designed by the implementation.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Rule {}

impl TypeFilter {
    /// A filter that keeps every type and field (Java's
    /// `TypeFilter.newTypeFilter()`).
    pub fn new() -> TypeFilter {
        TypeFilter::default()
    }

    /// Replaces the rules so far with one that keeps every type (Java's
    /// `includeAll`).
    pub fn include_all(self) -> TypeFilter {
        todo!()
    }

    /// Replaces the rules so far with one that keeps no type (Java's
    /// `excludeAll`).
    pub fn exclude_all(self) -> TypeFilter {
        todo!()
    }

    /// Keeps the type named `type_name`, with all of its fields (Java's
    /// `include(type)`).
    pub fn include(self, type_name: &str) -> TypeFilter {
        todo!()
    }

    /// Keeps the type named `type_name` and every type it refers to (Java's
    /// `includeRecursive(type)`).
    pub fn include_recursive(self, type_name: &str) -> TypeFilter {
        todo!()
    }

    /// Leaves out the type named `type_name` (Java's `exclude(type)`).
    pub fn exclude(self, type_name: &str) -> TypeFilter {
        todo!()
    }

    /// Leaves out the type named `type_name` and every type it refers to
    /// (Java's `excludeRecursive(type)`).
    pub fn exclude_recursive(self, type_name: &str) -> TypeFilter {
        todo!()
    }

    /// Keeps one field of an object type, and so the type (Java's
    /// `include(type, field)`).
    pub fn include_field(self, type_name: &str, field: &str) -> TypeFilter {
        todo!()
    }

    /// Keeps one field of an object type and every type the field refers
    /// to (Java's `includeRecursive(type, field)`).
    pub fn include_field_recursive(self, type_name: &str, field: &str) -> TypeFilter {
        todo!()
    }

    /// Leaves out one field of an object type (Java's `exclude(type,
    /// field)`); see the section above on when it takes effect.
    pub fn exclude_field(self, type_name: &str, field: &str) -> TypeFilter {
        todo!()
    }

    /// Leaves out one field of an object type and every type the field
    /// refers to (Java's `excludeRecursive(type, field)`). As with
    /// [`exclude_field`](TypeFilter::exclude_field), the field itself stays
    /// when a type-level rule includes its type.
    pub fn exclude_field_recursive(self, type_name: &str, field: &str) -> TypeFilter {
        todo!()
    }
}
