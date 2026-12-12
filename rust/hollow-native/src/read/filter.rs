// SPDX-License-Identifier: Apache-2.0

//! Type filters: which types and fields a state keeps.
//!
//! A [`TypeFilter`] is a list of rules. When a snapshot is read, the rules
//! are resolved against the snapshot's schemas into a [`Resolved`] filter,
//! which answers, per type and per field, whether it is kept; recursive
//! rules are expanded there, by following references through the schemas.
//! The resolution is Java's `TypeFilter.Builder.resolve` (as Go's
//! `read/type_filter.go` ports it): rules apply in order, each one setting
//! the action of every type and field it matches, so that the last
//! matching rule decides.

use std::collections::{HashMap, HashSet};

use crate::schema::{FieldType, Schema};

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
/// ```
/// use hollow_native::read::{ReadOptions, TypeFilter};
///
/// // Movies only: not the set of actors, nor the actors.
/// let movies_only = TypeFilter::new().exclude_field_recursive("Movie", "actors");
///
/// // Nothing but Actor and what it references.
/// let actors_only = TypeFilter::new().exclude_all().include_recursive("Actor");
/// # let blob = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/edge-dedup-snapshot-1.blob"))?;
///
/// // The data model of `blob` is Movie { long id; String title; ListOfString tags; }.
/// let state = ReadOptions::new()
///     .filter(TypeFilter::new().exclude_all().include("Movie"))
///     .read_snapshot(&blob[..])?;
/// let kept: Vec<&str> = state.types().iter().map(|t| t.name()).collect();
/// assert_eq!(kept, ["Movie"]);
///
/// let state = ReadOptions::new()
///     .filter(TypeFilter::new().exclude_all().include_recursive("Movie"))
///     .read_snapshot(&blob[..])?;
/// assert_eq!(state.types().len(), 3);
/// # Ok::<(), Box<dyn std::error::Error>>(())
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
    /// The rules after the implicit first one, which keeps every type.
    rules: Vec<Rule>,
}

/// One rule of a [`TypeFilter`]: what it matches, and what it does there.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Rule {
    scope: Scope,
    action: Action,
}

/// What a rule matches.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Scope {
    /// Every type and field.
    All,
    /// A type, and every field of it.
    Type(String),
    /// One field of an object type.
    Field(String, String),
}

/// What a rule does to what it matches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Action {
    Include,
    IncludeRecursive,
    Exclude,
    ExcludeRecursive,
}

impl Action {
    fn included(self) -> bool {
        matches!(self, Action::Include | Action::IncludeRecursive)
    }

    fn recursive(self) -> bool {
        matches!(self, Action::IncludeRecursive | Action::ExcludeRecursive)
    }
}

impl Rule {
    /// The rule's action on a type (`field` `None`) or a field, or `None`
    /// when it does not match it. A type rule matches the type's fields
    /// too; a field rule does not match its type.
    fn apply(&self, type_name: &str, field: Option<&str>) -> Option<Action> {
        let matches = match &self.scope {
            Scope::All => true,
            Scope::Type(t) => t == type_name,
            Scope::Field(t, f) => t == type_name && field == Some(f.as_str()),
        };
        matches.then_some(self.action)
    }
}

impl TypeFilter {
    /// A filter that keeps every type and field (Java's
    /// `TypeFilter.newTypeFilter()`).
    pub fn new() -> TypeFilter {
        TypeFilter::default()
    }

    fn with(mut self, scope: Scope, action: Action) -> TypeFilter {
        self.rules.push(Rule { scope, action });
        self
    }

    fn type_rule(self, type_name: &str, action: Action) -> TypeFilter {
        self.with(Scope::Type(type_name.to_owned()), action)
    }

    fn field_rule(self, type_name: &str, field: &str, action: Action) -> TypeFilter {
        self.with(Scope::Field(type_name.to_owned(), field.to_owned()), action)
    }

    /// Replaces the rules so far with one that keeps every type (Java's
    /// `includeAll`).
    pub fn include_all(self) -> TypeFilter {
        TypeFilter::new().with(Scope::All, Action::Include)
    }

    /// Replaces the rules so far with one that keeps no type (Java's
    /// `excludeAll`).
    pub fn exclude_all(self) -> TypeFilter {
        TypeFilter::new().with(Scope::All, Action::Exclude)
    }

    /// Keeps the type named `type_name`, with all of its fields (Java's
    /// `include(type)`).
    pub fn include(self, type_name: &str) -> TypeFilter {
        self.type_rule(type_name, Action::Include)
    }

    /// Keeps the type named `type_name` and every type it refers to (Java's
    /// `includeRecursive(type)`).
    pub fn include_recursive(self, type_name: &str) -> TypeFilter {
        self.type_rule(type_name, Action::IncludeRecursive)
    }

    /// Leaves out the type named `type_name` (Java's `exclude(type)`).
    pub fn exclude(self, type_name: &str) -> TypeFilter {
        self.type_rule(type_name, Action::Exclude)
    }

    /// Leaves out the type named `type_name` and every type it refers to
    /// (Java's `excludeRecursive(type)`).
    pub fn exclude_recursive(self, type_name: &str) -> TypeFilter {
        self.type_rule(type_name, Action::ExcludeRecursive)
    }

    /// Keeps one field of an object type, and so the type (Java's
    /// `include(type, field)`).
    pub fn include_field(self, type_name: &str, field: &str) -> TypeFilter {
        self.field_rule(type_name, field, Action::Include)
    }

    /// Keeps one field of an object type and every type the field refers
    /// to (Java's `includeRecursive(type, field)`).
    pub fn include_field_recursive(self, type_name: &str, field: &str) -> TypeFilter {
        self.field_rule(type_name, field, Action::IncludeRecursive)
    }

    /// Leaves out one field of an object type (Java's `exclude(type,
    /// field)`); see the section above on when it takes effect.
    pub fn exclude_field(self, type_name: &str, field: &str) -> TypeFilter {
        self.field_rule(type_name, field, Action::Exclude)
    }

    /// Leaves out one field of an object type and every type the field
    /// refers to (Java's `excludeRecursive(type, field)`). As with
    /// [`exclude_field`](TypeFilter::exclude_field), the field itself stays
    /// when a type-level rule includes its type.
    pub fn exclude_field_recursive(self, type_name: &str, field: &str) -> TypeFilter {
        self.field_rule(type_name, field, Action::ExcludeRecursive)
    }

    /// The filter resolved against the schemas of a data model: recursive
    /// rules expanded, and the last action on each type and field kept.
    /// `None` when the filter keeps everything.
    pub(crate) fn resolve(&self, schemas: &[Schema]) -> Option<Resolved> {
        if self.rules.is_empty() {
            return None;
        }
        let by_name: HashMap<&str, &Schema> = schemas.iter().map(|s| (s.name(), s)).collect();
        let mut resolved = Resolved::default();
        let keep_all = Rule {
            scope: Scope::All,
            action: Action::Include,
        };
        for rule in std::iter::once(&keep_all).chain(&self.rules) {
            for schema in schemas {
                let action = rule.apply(schema.name(), None);
                resolved.visit(Matcher::Rule(rule), action, schema.name(), &by_name);
            }
        }
        Some(resolved)
    }
}

/// What decides the action on the fields of a type being resolved: the
/// rule itself, or, below a recursive rule, the recursive action, which
/// applies to everything it reaches.
#[derive(Clone, Copy)]
enum Matcher<'a> {
    Rule(&'a Rule),
    Recursive(Action),
}

impl Matcher<'_> {
    fn apply(self, type_name: &str, field: &str) -> Option<Action> {
        match self {
            Matcher::Rule(rule) => rule.apply(type_name, Some(field)),
            Matcher::Recursive(action) => Some(action),
        }
    }
}

/// A [`TypeFilter`] resolved against the schemas of a data model: for each
/// type and field, the action of the last rule that reached it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Resolved {
    types: HashMap<String, Action>,
    fields: HashMap<String, HashMap<String, Action>>,
}

impl Resolved {
    /// Whether the type named `type_name` is kept: it, or one of its
    /// fields, is included.
    pub(crate) fn includes_type(&self, type_name: &str) -> bool {
        self.types.get(type_name).is_some_and(|a| a.included())
            || self
                .fields
                .get(type_name)
                .is_some_and(|fields| fields.values().any(|a| a.included()))
    }

    /// Whether the field `field` of the type `type_name` is kept: its type,
    /// or the field itself, is included.
    pub(crate) fn includes_field(&self, type_name: &str, field: &str) -> bool {
        self.types.get(type_name).is_some_and(|a| a.included())
            || self
                .fields
                .get(type_name)
                .and_then(|fields| fields.get(field))
                .is_some_and(|a| a.included())
    }

    /// Applies `action` (the matcher's action on the type, if any) to the
    /// type named `type_name` and its fields, and follows the references of
    /// a recursive action, through a worklist: the schemas come from a blob,
    /// and a chain of references as long as it may declare must not grow
    /// the stack.
    ///
    /// Below a recursive action everything reached gets that same action,
    /// so the order in which types are visited does not change the result.
    fn visit<'s>(
        &mut self,
        matcher: Matcher<'_>,
        action: Option<Action>,
        type_name: &'s str,
        by_name: &HashMap<&str, &'s Schema>,
    ) {
        let mut visited: HashSet<(&'s str, Option<Action>)> = HashSet::new();
        let mut pending = vec![(matcher, action, type_name)];
        while let Some((matcher, action, type_name)) = pending.pop() {
            if !visited.insert((type_name, action)) {
                continue;
            }
            if let Some(action) = action {
                self.types.insert(type_name.to_owned(), action);
            }
            let Some(&schema) = by_name.get(type_name) else {
                continue;
            };
            let recursive = action.filter(|a| a.recursive());
            let mut descend = |target: &'s str, action: Action| {
                pending.push((Matcher::Recursive(action), Some(action), target))
            };
            match schema {
                Schema::Object(object) => {
                    for field in object.fields() {
                        let field_action = matcher.apply(type_name, field.name());
                        if let Some(a) = field_action {
                            self.fields
                                .entry(type_name.to_owned())
                                .or_default()
                                .insert(field.name().to_owned(), a);
                        }
                        let below = field_action.filter(|a| a.recursive()).or(recursive);
                        if let (Some(below), FieldType::Reference(target)) =
                            (below, field.field_type())
                        {
                            descend(target, below);
                        }
                    }
                }
                Schema::List(list) => {
                    if let Some(a) = recursive {
                        descend(list.element_type(), a);
                    }
                }
                Schema::Set(set) => {
                    if let Some(a) = recursive {
                        descend(set.element_type(), a);
                    }
                }
                Schema::Map(map) => {
                    if let Some(a) = recursive {
                        descend(map.key_type(), a);
                        descend(map.value_type(), a);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema;

    /// The documentation's data model.
    const MODEL: &str = "Movie @PrimaryKey(id) { long id; String title; SetOfActor actors; MapOfStringToAward awards; }
        String { string value; }
        SetOfActor Set<Actor>;
        Actor { long id; String name; ListOfString aliases; }
        ListOfString List<String>;
        MapOfStringToAward Map<String, Award>;
        Award { int year; }
        Unrelated { int x; }";

    /// The kept types, and the kept fields of each kept object type.
    fn kept(filter: TypeFilter) -> Vec<String> {
        let schemas = schema::parse_all(MODEL).unwrap();
        let resolved = filter.resolve(&schemas);
        let includes_type = |t: &str| resolved.as_ref().is_none_or(|r| r.includes_type(t));
        let includes_field =
            |t: &str, f: &str| resolved.as_ref().is_none_or(|r| r.includes_field(t, f));
        let mut out = Vec::new();
        for s in &schemas {
            if !includes_type(s.name()) {
                continue;
            }
            match s {
                Schema::Object(o) => {
                    let fields: Vec<&str> = o
                        .fields()
                        .iter()
                        .map(|f| f.name())
                        .filter(|f| includes_field(s.name(), f))
                        .collect();
                    out.push(format!("{}({})", s.name(), fields.join(",")));
                }
                _ => out.push(s.name().to_owned()),
            }
        }
        out
    }

    const ALL: &[&str] = &[
        "Movie(id,title,actors,awards)",
        "String(value)",
        "SetOfActor",
        "Actor(id,name,aliases)",
        "ListOfString",
        "MapOfStringToAward",
        "Award(year)",
        "Unrelated(x)",
    ];

    #[test]
    fn keeps_everything_by_default() {
        assert_eq!(TypeFilter::new().resolve(&[]).map(|_| ()), None);
        assert_eq!(kept(TypeFilter::new()), ALL);
        assert_eq!(kept(TypeFilter::new().include_all()), ALL);
        assert_eq!(kept(TypeFilter::new().exclude_all()), Vec::<String>::new());
        // include_all and exclude_all replace the rules before them.
        assert_eq!(kept(TypeFilter::new().exclude("Movie").include_all()), ALL);
    }

    #[test]
    fn type_rules_apply_in_order() {
        assert_eq!(
            kept(
                TypeFilter::new()
                    .exclude_all()
                    .include("Movie")
                    .include("String")
            ),
            ["Movie(id,title,actors,awards)", "String(value)"]
        );
        assert_eq!(
            kept(
                TypeFilter::new()
                    .exclude("Unrelated")
                    .exclude("Award")
                    .include("Award")
            ),
            &ALL[..7]
        );
        // A rule naming a type the model lacks, or an empty name, matches
        // nothing.
        assert_eq!(kept(TypeFilter::new().exclude("Nope").exclude("")), ALL);
    }

    #[test]
    fn recursive_rules_follow_references() {
        assert_eq!(
            kept(TypeFilter::new().exclude_all().include_recursive("Actor")),
            ["String(value)", "Actor(id,name,aliases)", "ListOfString"]
        );
        assert_eq!(
            kept(TypeFilter::new().exclude_recursive("SetOfActor")),
            [
                "Movie(id,title,actors,awards)",
                "MapOfStringToAward",
                "Award(year)",
                "Unrelated(x)"
            ]
        );
        // Maps lead to their keys and values.
        assert_eq!(
            kept(
                TypeFilter::new()
                    .exclude_all()
                    .include_recursive("MapOfStringToAward")
            ),
            ["String(value)", "MapOfStringToAward", "Award(year)"]
        );
    }

    /// A chain of references as long as a hostile header may declare is
    /// followed without recursion: on a small stack.
    #[test]
    fn long_reference_chains_resolve_on_a_small_stack() {
        const N: usize = 100_000;
        let test = concat!(
            module_path!(),
            "::long_reference_chains_resolve_on_a_small_stack"
        );
        crate::test_util::on_small_stack(test, || {
            let schemas: Vec<Schema> = (0..N)
                .map(|i| {
                    let field =
                        schema::Field::new("r", FieldType::Reference(format!("T{}", i + 1)));
                    schema::ObjectSchema::new(format!("T{i}"), vec![field], &[])
                        .unwrap()
                        .into()
                })
                .collect();
            let resolved = TypeFilter::new()
                .exclude_all()
                .include_recursive("T0")
                .resolve(&schemas)
                .unwrap();
            let kept = schemas
                .iter()
                .filter(|s| resolved.includes_type(s.name()))
                .count();
            assert_eq!(kept, N);
        });
    }

    /// Excluding a field of a type a type-level rule includes does nothing
    /// to the field (Java's behaviour); its recursive form still removes
    /// what the field leads to.
    #[test]
    fn excluded_fields_stay_when_their_type_is_included() {
        assert_eq!(kept(TypeFilter::new().exclude_field("Movie", "title")), ALL);
        assert_eq!(
            kept(TypeFilter::new().exclude_field_recursive("Movie", "actors")),
            // String too: Actor refers to it, whoever else does.
            [
                "Movie(id,title,actors,awards)",
                "MapOfStringToAward",
                "Award(year)",
                "Unrelated(x)"
            ]
        );
    }

    /// A field rule on an excluded type keeps the type with that field
    /// only; its recursive form keeps what the field leads to.
    #[test]
    fn field_rules_keep_part_of_an_excluded_type() {
        assert_eq!(
            kept(TypeFilter::new().exclude_all().include_field("Movie", "id")),
            ["Movie(id)"]
        );
        assert_eq!(
            kept(
                TypeFilter::new()
                    .exclude("Movie")
                    .include_field("Movie", "id")
                    .include_field("Movie", "title")
                    .exclude_field("Movie", "id")
            ),
            [
                "Movie(title)",
                "String(value)",
                "SetOfActor",
                "Actor(id,name,aliases)",
                "ListOfString",
                "MapOfStringToAward",
                "Award(year)",
                "Unrelated(x)"
            ]
        );
        assert_eq!(
            kept(
                TypeFilter::new()
                    .exclude_all()
                    .include_field_recursive("Movie", "actors")
            ),
            [
                "Movie(actors)",
                "String(value)",
                "SetOfActor",
                "Actor(id,name,aliases)",
                "ListOfString"
            ]
        );
    }

    /// A cycle of references ends the expansion.
    #[test]
    fn recursion_stops_at_cycles() {
        let schemas = schema::parse_all("A { B b; } B { A a; C c; } C { int x; }").unwrap();
        let resolved = TypeFilter::new()
            .exclude_all()
            .include_recursive("A")
            .resolve(&schemas)
            .unwrap();
        assert!(["A", "B", "C"].iter().all(|t| resolved.includes_type(t)));
    }
}
