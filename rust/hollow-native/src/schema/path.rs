// SPDX-License-Identifier: Apache-2.0

//! Field paths over a data model's schemas, resolved as Java's
//! `FieldPaths.createFieldPath` resolves them: the one place the rules are
//! written. The read side binds the steps to the type states of a read
//! state (`read::path`), the write side to the records of a write state
//! (the set and map key hasher, `Mutations`' key encoder).
//!
//! A path is a dotted list of names from a root type. Each name is a field
//! of an object type; with [`PathRules::traverse`], also `element` of a
//! list or set and `key` or `value` of a map. Only the last name may lead
//! to a value rather than a type.
//!
//! With [`PathRules::auto_expand`] (keys: unique keys, primary keys, the
//! hash keys of sets and maps), a path that ends at a reference is
//! *expanded*: into the referenced type's only field, or into its
//! single-field primary key, repeatedly, until it reaches a value; a path
//! ending in `!` is not expanded (Java's `createFieldPathForPrimaryKey`).
//!
//! The schemas may come from a blob, so resolving is iterative and bounded:
//! an expansion that enters the same type twice would never end, and is
//! refused once it has entered more types than the data model holds.

use std::collections::{HashMap, HashSet};

use super::Schema;

/// What one step of a resolved path reads from its type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StepKind {
    /// The field at this position of an object type.
    Field(usize),
    /// The elements of a list or set type.
    Element,
    /// The keys of a map type.
    MapKey,
    /// The values of a map type.
    MapValue,
}

/// One step of a resolved path: the schema of the type it reads from, and
/// what it reads.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Step<'s> {
    /// The schema of the type the step reads from.
    pub(crate) schema: &'s Schema,
    /// What the step reads.
    pub(crate) kind: StepKind,
}

impl<'s> Step<'s> {
    /// The name of the type the step reads from.
    pub(crate) fn type_name(&self) -> &'s str {
        self.schema.name()
    }

    /// The type the step leads to: the referenced type of a reference
    /// field, a collection's element type, a map's key or value type; `None`
    /// for a field holding a value.
    pub(crate) fn leads_to(&self) -> Option<&'s str> {
        match (self.schema, self.kind) {
            (Schema::Object(o), StepKind::Field(i)) => o.fields()[i].field_type().referenced_type(),
            (Schema::List(l), StepKind::Element) => Some(l.element_type()),
            (Schema::Set(s), StepKind::Element) => Some(s.element_type()),
            (Schema::Map(m), StepKind::MapKey) => Some(m.key_type()),
            (Schema::Map(m), StepKind::MapValue) => Some(m.value_type()),
            _ => None,
        }
    }
}

/// Why a path cannot be resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PathError {
    /// A type the path crosses is not in the data model: filtered out, or
    /// never registered (Java's `NOT_BINDABLE`).
    NotBindable(String),
    /// The path does not name a field, steps into a value, or cannot be
    /// expanded.
    Invalid(String),
}

impl PathError {
    /// What is wrong, for an error message.
    pub(crate) fn reason(&self) -> &str {
        match self {
            PathError::NotBindable(reason) | PathError::Invalid(reason) => reason,
        }
    }
}

/// How a path is resolved.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PathRules {
    /// Expand a path that ends at a reference (keys); a trailing `!` on the
    /// path turns it off.
    pub(crate) auto_expand: bool,
    /// Allow `element`, `key` and `value` names (hash indexes).
    pub(crate) traverse: bool,
}

impl PathRules {
    /// The rules of primary keys, unique keys and set and map hash keys.
    pub(crate) const KEY: PathRules = PathRules {
        auto_expand: true,
        traverse: false,
    };
    /// The rules of hash index paths.
    pub(crate) const HASH_INDEX: PathRules = PathRules {
        auto_expand: false,
        traverse: true,
    };
}

/// Resolves `path` from the type `root` over the schemas `lookup` finds
/// by name, of which there are `type_count`. With [`PathRules::KEY`], a
/// trailing `!` stops the expansion.
pub(crate) fn resolve<'s>(
    lookup: impl Fn(&str) -> Option<&'s Schema>,
    type_count: usize,
    root: &str,
    path: &str,
    rules: PathRules,
) -> Result<Vec<Step<'s>>, PathError> {
    let (path, auto_expand) = match path.strip_suffix('!') {
        Some(path) if rules.auto_expand => (path, false),
        _ => (path, rules.auto_expand),
    };
    let mut steps = Vec::new();
    let leads_to = walk(&lookup, root, path, rules.traverse, &mut steps)?;
    if !auto_expand {
        return Ok(steps);
    }
    // Each expansion enters a type, and what it does there depends on the
    // type alone: entering a type a second time means it never ends, which
    // is certain once it has entered more types than there are.
    let mut budget = type_count;
    let mut next = leads_to.map(|name| lookup(name).ok_or_else(|| not_bindable(name)));
    while let Some(schema) = next {
        let schema = schema?;
        budget = budget
            .checked_sub(1)
            .ok_or_else(|| never_ends(schema.name()))?;
        next = expand_into(&lookup, schema, &mut steps)?
            .map(|name| lookup(name).ok_or_else(|| not_bindable(name)));
    }
    Ok(steps)
}

/// One step of an expansion: appends the steps that enter `schema` (its
/// only field, or the path of its single-field primary key) and returns
/// the type they lead to, `None` when they reach a value or when the key
/// ends in `!`.
fn expand_into<'s>(
    lookup: &impl Fn(&str) -> Option<&'s Schema>,
    schema: &'s Schema,
    steps: &mut Vec<Step<'s>>,
) -> Result<Option<&'s str>, PathError> {
    let type_name = schema.name();
    let Schema::Object(object) = schema else {
        return Err(PathError::Invalid(format!(
            "the path cannot be expanded into {} type {type_name}",
            schema.kind()
        )));
    };
    match (object.fields(), object.primary_key()) {
        ([field], _) => {
            steps.push(Step {
                schema,
                kind: StepKind::Field(0),
            });
            Ok(field.field_type().referenced_type())
        }
        (_, Some([key])) => {
            // Java resolves the key as a primary key path of its own
            // (`createFieldPathForPrimaryKey`): a trailing `!` is stripped
            // and ends the expansion there.
            let (key, expand_key) = match key.strip_suffix('!') {
                Some(key) => (key, false),
                None => (key.as_str(), true),
            };
            let leads_to = walk(lookup, type_name, key, false, steps)?;
            Ok(leads_to.filter(|_| expand_key))
        }
        _ => Err(PathError::Invalid(format!(
            "the path cannot be expanded into {type_name}, which has more than one \
             field and no single-field primary key"
        ))),
    }
}

/// Checks key paths ([`PathRules::KEY`]) over one data model, remembering
/// what expanding into each type gives: checking every key of a data model
/// is then linear in its size, however long its chains of single-field
/// keys (a hostile blob's schemas may chain every type to the next). What
/// [`resolve`] accepts, it accepts, with the same reasons, but for an empty
/// path (or `!` alone), which it refuses: [`resolve`] expands it from the
/// type itself, as Java does, but a data model declared or generated in
/// Rust names its key fields.
pub(crate) struct KeyChecker<'s, L> {
    lookup: L,
    /// The outcome of expanding into each type met so far.
    expanded: HashMap<&'s str, Result<(), PathError>>,
}

impl<'s, L: Fn(&str) -> Option<&'s Schema>> KeyChecker<'s, L> {
    /// A checker over the schemas `lookup` finds by name.
    pub(crate) fn new(lookup: L) -> KeyChecker<'s, L> {
        KeyChecker {
            lookup,
            expanded: HashMap::new(),
        }
    }

    /// Checks the key path `path` from the type `root`.
    pub(crate) fn check(&mut self, root: &str, path: &str) -> Result<(), PathError> {
        let (path, auto_expand) = match path.strip_suffix('!') {
            Some(path) => (path, false),
            None => (path, true),
        };
        if path.is_empty() {
            return Err(PathError::Invalid("the path is empty".to_owned()));
        }
        let mut steps = Vec::new();
        let leads_to = walk(&self.lookup, root, path, false, &mut steps)?;
        match leads_to {
            Some(name) if auto_expand => self.expand(name),
            _ => Ok(()),
        }
    }

    /// The outcome of expanding into the type `name`: follows the
    /// expansion until it ends or meets a type whose outcome is known, and
    /// records the outcome for every type it entered.
    fn expand(&mut self, name: &str) -> Result<(), PathError> {
        // In order, and as a set: a chain may be as long as the model.
        let mut entered: Vec<&'s str> = Vec::new();
        let mut seen: HashSet<&'s str> = HashSet::new();
        let mut next = Some((self.lookup)(name).ok_or_else(|| not_bindable(name)));
        let mut steps = Vec::new();
        let outcome = loop {
            let schema = match next {
                None => break Ok(()),
                Some(Err(err)) => break Err(err),
                Some(Ok(schema)) => schema,
            };
            let name = schema.name();
            if let Some(known) = self.expanded.get(name) {
                break known.clone();
            }
            if !seen.insert(name) {
                break Err(never_ends(name));
            }
            entered.push(name);
            steps.clear();
            next = match expand_into(&self.lookup, schema, &mut steps) {
                Ok(leads_to) => {
                    leads_to.map(|name| (self.lookup)(name).ok_or_else(|| not_bindable(name)))
                }
                Err(err) => break Err(err),
            };
        };
        for name in entered {
            self.expanded.insert(name, outcome.clone());
        }
        outcome
    }
}

fn never_ends(type_name: &str) -> PathError {
    PathError::Invalid(format!("expanding into {type_name} never ends"))
}

fn not_bindable(type_name: &str) -> PathError {
    PathError::NotBindable(format!("type {type_name} is not in the data model"))
}

/// Appends the steps of the names of `path` from `root` to `steps`;
/// returns the type the last one leads to (`root` for an empty path).
fn walk<'s, 'p>(
    lookup: &impl Fn(&str) -> Option<&'s Schema>,
    root: &'p str,
    path: &str,
    traverse: bool,
    steps: &mut Vec<Step<'s>>,
) -> Result<Option<&'p str>, PathError>
where
    's: 'p,
{
    if path.is_empty() {
        return Ok(Some(root));
    }
    let mut leads_to = Some(root);
    let mut names = path.split('.').peekable();
    while let Some(name) = names.next() {
        let type_name = leads_to.unwrap_or_default();
        let schema = lookup(type_name).ok_or_else(|| not_bindable(type_name))?;
        let kind = match schema {
            Schema::Object(object) => {
                let Some(index) = object.fields().iter().position(|f| f.name() == name) else {
                    return Err(PathError::Invalid(format!(
                        "no field {name} in {type_name}"
                    )));
                };
                StepKind::Field(index)
            }
            _ if !traverse => {
                return Err(PathError::Invalid(format!(
                    "{type_name} is a {} type, which a key path cannot step into",
                    schema.kind()
                )));
            }
            Schema::List(_) | Schema::Set(_) if name == "element" => StepKind::Element,
            Schema::Map(_) if name == "key" => StepKind::MapKey,
            Schema::Map(_) if name == "value" => StepKind::MapValue,
            Schema::Map(_) => {
                return Err(PathError::Invalid(format!(
                    "map {type_name} has no {name:?}, only \"key\" and \"value\""
                )));
            }
            _ => {
                return Err(PathError::Invalid(format!(
                    "{} {type_name} has no {name:?}, only \"element\"",
                    schema.kind()
                )));
            }
        };
        let step = Step { schema, kind };
        leads_to = step.leads_to();
        steps.push(step);
        if names.peek().is_some() && leads_to.is_none() {
            return Err(PathError::Invalid(format!(
                "{type_name}.{name} is a value, which a path cannot step into"
            )));
        }
    }
    Ok(leads_to)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{Field, FieldType, ObjectSchema, parse_all};

    /// Resolves a key path, and checks that the [`KeyChecker`] agrees.
    fn bind(text: &str, root: &str, path: &str) -> Result<Vec<(String, StepKind)>, PathError> {
        let schemas = parse_all(text).unwrap();
        bind_over(&schemas, root, path)
    }

    fn bind_over(
        schemas: &[Schema],
        root: &str,
        path: &str,
    ) -> Result<Vec<(String, StepKind)>, PathError> {
        let lookup = |name: &str| schemas.iter().find(|s| s.name() == name);
        let resolved = resolve(lookup, schemas.len(), root, path, PathRules::KEY).map(|steps| {
            steps
                .into_iter()
                .map(|s| (s.type_name().to_owned(), s.kind))
                .collect()
        });
        if !path.trim_end_matches('!').is_empty() {
            let checked = KeyChecker::new(lookup).check(root, path);
            assert_eq!(
                checked,
                resolved.clone().map(drop),
                "checker and resolver disagree on {root}.{path}"
            );
        }
        resolved
    }

    const MODEL: &str = "
        Movie @PrimaryKey(id) { long id; String title; Country country; }
        String { string value; }
        Country @PrimaryKey(code) { String code; int population; }
        Pair { int a; int b; }
        Holder { Pair pair; }
    ";

    #[test]
    fn paths_follow_references_and_expand() {
        let s = |t: &str, f| (t.to_owned(), StepKind::Field(f));
        assert_eq!(bind(MODEL, "Movie", "id"), Ok(vec![s("Movie", 0)]));
        // A reference expands into a single-field type.
        assert_eq!(
            bind(MODEL, "Movie", "title"),
            Ok(vec![s("Movie", 1), s("String", 0)])
        );
        // ... and into a single-field primary key, recursively.
        assert_eq!(
            bind(MODEL, "Movie", "country"),
            Ok(vec![s("Movie", 2), s("Country", 0), s("String", 0)])
        );
        // "!" stops the expansion.
        assert_eq!(bind(MODEL, "Movie", "title!"), Ok(vec![s("Movie", 1)]));
        assert_eq!(
            bind(MODEL, "Movie", "country.population"),
            Ok(vec![s("Movie", 2), s("Country", 1)])
        );
    }

    #[test]
    fn bad_paths() {
        let invalid = |r: Result<_, PathError>| matches!(r, Err(PathError::Invalid(_)));
        let not_bindable = |r: Result<_, PathError>| matches!(r, Err(PathError::NotBindable(_)));
        assert!(invalid(bind(MODEL, "Movie", "nope")));
        assert!(invalid(bind(MODEL, "Movie", "id.x")));
        assert!(invalid(bind(MODEL, "Holder", "pair")));
        assert!(not_bindable(bind(MODEL, "Nobody", "id")));
        assert!(
            not_bindable(bind("A { B b; }", "A", "b")),
            "expanding into a type that is not registered"
        );
    }

    /// What a path resolves to, as Java's `FieldPaths` names it: the
    /// segments `Type.name`, or the kind of error.
    #[derive(Debug, PartialEq, Eq)]
    enum Want {
        Path(Vec<String>),
        Invalid,
        NotBindable,
    }

    fn path(segments: &[&str]) -> Want {
        Want::Path(segments.iter().map(|s| s.to_string()).collect())
    }

    /// The data model of the table below. `Gone` is referred to but not in
    /// the model (a type a filter left out, or never registered).
    const TABLE_MODEL: &str = "
        Movie @PrimaryKey(id) {
            long id; String title; Country country; Pair pair; Compound c;
            ListOfInt tags; MapOfIntToString names; Gone gone; Wrapper w;
        }
        String { string value; }
        Int { int value; }
        Country @PrimaryKey(code) { String code; int population; }
        Pair { int a; int b; }
        Compound @PrimaryKey(a, b) { int a; int b; }
        Wrapper { ListOfInt list; }
        Keyed @PrimaryKey(gone) { Gone gone; int x; }
        KeyedDeep @PrimaryKey(gone.x) { Gone gone; int x; }
        ListOfInt List<Int>;
        SetOfInt Set<Int>;
        SetOfSetOfInt Set<SetOfInt>;
        MapOfIntToString Map<Int,String>;
    ";

    fn resolve_in_table(root: &str, path: &str, rules: PathRules) -> Want {
        let schemas = parse_all(TABLE_MODEL).unwrap();
        let lookup = |name: &str| schemas.iter().find(|s| s.name() == name);
        match resolve(lookup, schemas.len(), root, path, rules) {
            Ok(steps) => {
                let names: Vec<String> = steps
                    .iter()
                    .map(|s| {
                        let name = match (s.schema, s.kind) {
                            (Schema::Object(o), StepKind::Field(i)) => o.fields()[i].name(),
                            (_, StepKind::Element) => "element",
                            (_, StepKind::MapKey) => "key",
                            (_, StepKind::MapValue) => "value",
                            _ => unreachable!(),
                        };
                        format!("{}.{name}", s.type_name())
                    })
                    .collect();
                Want::Path(names)
            }
            Err(PathError::Invalid(_)) => Want::Invalid,
            Err(PathError::NotBindable(_)) => Want::NotBindable,
        }
    }

    /// Key paths (primary keys, unique keys, the hash keys of sets and
    /// maps): Java's `FieldPaths.createFieldPathForPrimaryKey` (lines
    /// 52-65), `createFieldPath` with `autoExpand` unless the path ends in
    /// `!`, no `element`, `key` or `value`, no full path required. Line
    /// numbers are those of `FieldPaths.java` in Hollow 7.17.0. Java's
    /// error kinds map to `Invalid` (NOT_FOUND, NOT_TRAVERSABLE,
    /// NOT_EXPANDABLE) and `NotBindable` (NOT_BINDABLE).
    #[test]
    fn key_paths_resolve_as_java_does() {
        use Want::*;
        #[rustfmt::skip]
        let table: Vec<(&str, &str, Want, &str)> = vec![
            // (a) What a segment may name: a field of an object type.
            ("Movie", "id", path(&["Movie.id"]), "141-148"),
            ("Movie", "nope", Invalid, "141-145: NOT_FOUND"),
            ("Movie", "id.x", Invalid, "178-181: a value cannot be stepped into"),
            ("Movie", "country.population", path(&["Movie.country", "Country.population"]), "147-148"),
            ("Movie", "title.value", path(&["Movie.title", "String.value"]), "147-148"),
            ("Movie", "a!.b", Invalid, "141-145: `!` only ends a path"),
            // (b) Expansion at the end of the path: through a single-field
            // type, repeatedly ...
            ("Movie", "title", path(&["Movie.title", "String.value"]), "191-196"),
            // ... through a single-field primary key, resolved as a key path
            // of its own (and expanded by it).
            ("Movie", "country", path(&["Movie.country", "Country.code", "String.value"]), "197-213"),
            // A single-field type is entered by its field, before its key.
            ("Movie", "w", Invalid, "191-196 then 219-221: Wrapper's field leads to a list"),
            // No single field and no single-field key: not expandable.
            ("Movie", "pair", Invalid, "214-218: NOT_EXPANDABLE"),
            // A field keyed by a compound key is not expanded either: it
            // needs `c.a`, `c.b`, or `c!` for the reference itself.
            ("Movie", "c", Invalid, "214-218: NOT_EXPANDABLE"),
            ("Movie", "c.a", path(&["Movie.c", "Compound.a"]), "147-148"),
            ("Movie", "c!", path(&["Movie.c"]), "54-55: no expansion"),
            // A trailing `!` stops the expansion, at a reference ...
            ("Movie", "title!", path(&["Movie.title"]), "54-55"),
            // ... and changes nothing on a value field.
            ("Movie", "id!", path(&["Movie.id"]), "54-55, 184"),
            // Only one `!` is stripped.
            ("Movie", "id!!", Invalid, "54-55 then 141-145"),
            // An empty path expands from the root type itself.
            ("Movie", "", path(&["Movie.id"]), "123, 184-213"),
            ("String", "", path(&["String.value"]), "123, 191-196"),
            ("Pair", "", Invalid, "123, 214-218"),
            ("Movie", "!", path(&[]), "54-55, 123: no segments"),
            // (c) `element`, `key` and `value` are not allowed: a key path
            // never steps into a list, set or map ...
            ("Movie", "tags.element", Invalid, "173-175: NOT_TRAVERSABLE"),
            ("Movie", "names.key", Invalid, "173-175: NOT_TRAVERSABLE"),
            ("SetOfInt", "element", Invalid, "173-175: NOT_TRAVERSABLE"),
            // ... nor expands into one.
            ("Movie", "tags", Invalid, "219-221: NOT_EXPANDABLE"),
            ("Movie", "tags!", path(&["Movie.tags"]), "54-55"),
            // The hash key of a set of sets (paths from its element type,
            // a set): nothing but an empty path, which is not expandable.
            ("SetOfInt", "", Invalid, "123, 219-221"),
            ("SetOfInt", "value", Invalid, "173-175"),
            // The key of a map's key type, from it (Int).
            ("Int", "value", path(&["Int.value"]), "141-148"),
            // (d) A type not in the model: the root, a segment, or a type
            // the expansion enters (Java: NOT_BINDABLE at 130-134; entering
            // one throws a NullPointerException at 188).
            ("Gone", "x", NotBindable, "130-134"),
            ("Movie", "gone.x", NotBindable, "130-134"),
            ("Movie", "gone", NotBindable, "186-188: Java's NullPointerException"),
            ("Movie", "gone!", path(&["Movie.gone"]), "54-55: not entered"),
            // Through a single-field key that enters one (Java: the nested
            // resolution's NullPointerException at 188), or crosses one
            // (Java: NOT_BINDABLE, wrapped as NOT_EXPANDABLE at 204-210).
            ("Keyed", "", NotBindable, "197-203, 186-188"),
            ("KeyedDeep", "", NotBindable, "197-210"),
        ];
        for (root, p, want, line) in &table {
            let (root, path) = (*root, *p);
            let got = resolve_in_table(root, path, PathRules::KEY);
            assert_eq!(&got, want, "{root} {path:?} (FieldPaths.java {line})");
            if !path.trim_end_matches('!').is_empty() {
                let schemas = parse_all(TABLE_MODEL).unwrap();
                let lookup = |name: &str| schemas.iter().find(|s| s.name() == name);
                let checked = KeyChecker::new(lookup).check(root, path);
                assert_eq!(
                    checked.map_err(|e| matches!(e, PathError::NotBindable(_))),
                    match want {
                        Want::Path(_) => Ok(()),
                        Invalid => Err(false),
                        NotBindable => Err(true),
                    },
                    "the checker on {root} {path:?}"
                );
            }
        }
    }

    /// Hash index paths (match and select paths): Java's
    /// `FieldPaths.createFieldPathForHashIndex` (lines 77-79),
    /// `createFieldPath` without expansion, stepping into lists and sets
    /// (`element`) and maps (`key`, `value`), a path ending at a reference
    /// allowed (it matches the ordinal).
    #[test]
    fn hash_index_paths_resolve_as_java_does() {
        use Want::*;
        #[rustfmt::skip]
        let table: Vec<(&str, &str, Want, &str)> = vec![
            // (a) Segments: fields of object types, and ...
            ("Movie", "id", path(&["Movie.id"]), "141-148"),
            ("Movie", "nope", Invalid, "141-145"),
            ("Movie", "id.x", Invalid, "178-181"),
            // (c) ... `element` of a list or set, `key` and `value` of a map.
            ("Movie", "tags.element", path(&["Movie.tags", "ListOfInt.element"]), "149-159"),
            ("Movie", "tags.element.value", path(&["Movie.tags", "ListOfInt.element", "Int.value"]), "149-159"),
            ("Movie", "names.key.value", path(&["Movie.names", "MapOfIntToString.key", "Int.value"]), "160-172"),
            ("Movie", "names.value.value", path(&["Movie.names", "MapOfIntToString.value", "String.value"]), "160-172"),
            ("Movie", "tags.key", Invalid, "153-156: NOT_FOUND"),
            ("Movie", "names.element", Invalid, "167-169: NOT_FOUND"),
            ("SetOfSetOfInt", "element.element.value", path(&["SetOfSetOfInt.element", "SetOfInt.element", "Int.value"]), "149-159"),
            ("MapOfIntToString", "key", path(&["MapOfIntToString.key"]), "160-172"),
            // (b) No expansion: a path may end at a reference.
            ("Movie", "title", path(&["Movie.title"]), "78, 184"),
            ("Movie", "pair", path(&["Movie.pair"]), "78, 184"),
            ("Movie", "tags", path(&["Movie.tags"]), "78, 184"),
            // `!` is not stripped: it is part of a name.
            ("Movie", "title!", Invalid, "78, 141-145"),
            // An empty path selects the root record.
            ("Movie", "", path(&[]), "123, 224"),
            // (d) A type not in the model.
            ("Movie", "gone.x", NotBindable, "130-134"),
            ("Movie", "gone", path(&["Movie.gone"]), "not entered"),
        ];
        for (root, p, want, line) in &table {
            let (root, path) = (*root, *p);
            let got = resolve_in_table(root, path, PathRules::HASH_INDEX);
            assert_eq!(&got, want, "{root} {path:?} (FieldPaths.java {line})");
        }
    }

    /// A single-field primary key reached by an expansion is resolved as a
    /// primary key path of its own, as Java's `FieldPaths` does
    /// (`createFieldPathForPrimaryKey` on the key's path): its `!` is
    /// stripped, and stops the expansion at the field it names.
    #[test]
    fn a_nested_key_ending_in_bang_stops_the_expansion() {
        // The schema language has no `!` (nor has Java's): built in code.
        fn object(name: &str, fields: &[(&str, FieldType)], key: &[&str]) -> Schema {
            let fields = fields
                .iter()
                .map(|(n, t)| Field::new(*n, t.clone()))
                .collect();
            ObjectSchema::new(name, fields, key).unwrap().into()
        }
        let reference = |t: &str| FieldType::Reference(t.to_owned());
        let schemas = [
            object("C", &[("v", FieldType::Int), ("w", FieldType::Int)], &[]),
            object(
                "B",
                &[("c", reference("C")), ("y", FieldType::Int)],
                &["c!"],
            ),
            object("A", &[("b", reference("B")), ("x", FieldType::Int)], &["b"]),
            object(
                "B2",
                &[("c", reference("C")), ("y", FieldType::Int)],
                &["c"],
            ),
            object(
                "A2",
                &[("b", reference("B2")), ("x", FieldType::Int)],
                &["b"],
            ),
            object("S", &[("value", FieldType::String)], &[]),
            object(
                "E",
                &[("s", reference("S")), ("t", FieldType::Int)],
                &["s!"],
            ),
            object("D", &[("e", reference("E")), ("z", FieldType::Int)], &["e"]),
        ];
        let bind = |root: &str, path: &str| bind_over(&schemas, root, path);
        let s = |t: &str, f| (t.to_owned(), StepKind::Field(f));
        // `b` expands into B's key `c!`, which ends at the reference to C.
        assert_eq!(bind("A", "b"), Ok(vec![s("A", 0), s("B", 0)]));
        assert_eq!(bind("B", "c!"), Ok(vec![s("B", 0)]));
        // Without the `!`, C (two fields, no key) cannot be expanded.
        assert!(matches!(bind("A2", "b"), Err(PathError::Invalid(_))));
        // A nested `!` key stops before the single-field type it would
        // otherwise enter.
        assert_eq!(bind("D", "e"), Ok(vec![s("D", 0), s("E", 0)]));
        assert_eq!(bind("D", "e.s"), Ok(vec![s("D", 0), s("E", 0), s("S", 0)]));
    }

    /// A type that refers to itself expands forever; Java overflows its
    /// stack, this refuses the path.
    #[test]
    fn expansion_cycles_are_refused() {
        assert!(matches!(
            bind("A { A next; }", "A", "next"),
            Err(PathError::Invalid(why)) if why.contains("never ends")
        ));
        // Through two single-field primary keys.
        let model = "A @PrimaryKey(b) { B b; int x; } B @PrimaryKey(a) { A a; int y; }";
        assert!(matches!(
            bind(model, "A", "b"),
            Err(PathError::Invalid(why)) if why.contains("never ends")
        ));
        // Stopping the expansion binds.
        assert!(bind(model, "A", "b!").is_ok());
    }

    /// A chain of single-field primary keys as long as a hostile blob may
    /// declare resolves without recursion: on a small stack.
    #[test]
    fn long_expansions_resolve_on_a_small_stack() {
        const N: usize = 100_000;
        let test = concat!(module_path!(), "::long_expansions_resolve_on_a_small_stack");
        crate::test_util::on_small_stack(test, || {
            let schemas: Vec<Schema> = (0..=N)
                .map(|i| {
                    let fields = if i < N {
                        vec![
                            Field::new("r", FieldType::Reference(format!("T{}", i + 1))),
                            Field::new("x", FieldType::Int),
                        ]
                    } else {
                        vec![
                            Field::new("v", FieldType::Int),
                            Field::new("x", FieldType::Int),
                        ]
                    };
                    let key: &[&str] = if i < N { &["r"] } else { &["v"] };
                    ObjectSchema::new(format!("T{i}"), fields, key)
                        .unwrap()
                        .into()
                })
                .collect();
            let lookup = |name: &str| {
                let i: usize = name.strip_prefix('T')?.parse().ok()?;
                schemas.get(i)
            };
            let steps = resolve(lookup, N + 1, "T0", "r", PathRules::KEY).map(|s| s.len());
            assert_eq!(steps, Ok(N + 1));
        });
    }

    /// Checking the key of every type of such a chain is linear: each
    /// type's expansion is followed once (resolving each would follow
    /// the rest of the chain from every type, 5 * 10^9 steps). A cycle
    /// met on the way is refused once, for every type that leads to it.
    #[test]
    fn checking_every_key_of_a_long_chain_is_linear() {
        const N: usize = 100_000;
        let test = concat!(
            module_path!(),
            "::checking_every_key_of_a_long_chain_is_linear"
        );
        crate::test_util::on_small_stack(test, || {
            let schema = |i: usize, next: usize| -> Schema {
                let fields = vec![
                    Field::new("r", FieldType::Reference(format!("T{next}"))),
                    Field::new("x", FieldType::Int),
                ];
                ObjectSchema::new(format!("T{i}"), fields, &["r"])
                    .unwrap()
                    .into()
            };
            // T0 -> T1 -> ... -> TN, which ends at a value; then a chain
            // that ends in a cycle (U0 -> ... -> UN -> UN).
            let mut schemas: Vec<Schema> = (0..N).map(|i| schema(i, i + 1)).collect();
            schemas.push(
                ObjectSchema::new(format!("T{N}"), vec![Field::new("v", FieldType::Int)], &[])
                    .unwrap()
                    .into(),
            );
            let by_name: HashMap<String, usize> = schemas
                .iter()
                .enumerate()
                .map(|(i, s)| (s.name().to_owned(), i))
                .collect();
            let lookup = |name: &str| by_name.get(name).map(|&i| &schemas[i]);
            let mut checker = KeyChecker::new(lookup);
            for i in (0..N).rev().step_by(7).chain(0..N) {
                assert_eq!(checker.check(&format!("T{i}"), "r"), Ok(()));
            }
            let mut cyclic: Vec<Schema> = (0..N).map(|i| schema(i, i + 1)).collect();
            cyclic.push(schema(N, N));
            let lookup = |name: &str| {
                let i: usize = name.strip_prefix('T')?.parse().ok()?;
                cyclic.get(i)
            };
            let mut checker = KeyChecker::new(lookup);
            for i in 0..=N {
                assert!(matches!(
                    checker.check(&format!("T{i}"), "r"),
                    Err(PathError::Invalid(why)) if why.contains("never ends")
                ));
            }
        });
    }
}
