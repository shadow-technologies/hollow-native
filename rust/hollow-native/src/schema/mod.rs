// SPDX-License-Identifier: Apache-2.0

//! The types of a Hollow data model.
//!
//! A data model is a set of types, each described by a [`Schema`] and
//! identified by its name. A type is of one of four kinds ([`SchemaKind`]):
//!
//! - an **object** type ([`ObjectSchema`]) has named [`Field`]s. A field
//!   holds a scalar stored in the record (`int`, `long`, `float`, `double`,
//!   `boolean`, `string`, `bytes`) or a reference to a record of another
//!   type ([`FieldType`]). An object type may have a *primary key*: the
//!   field paths that identify its records, such as `id` or
//!   `actor.actorId` (a path follows references with dots).
//! - a **list** type ([`ListSchema`]) holds ordered references to records
//!   of its element type.
//! - a **set** type ([`SetSchema`]) holds distinct references to records of
//!   its element type, in a hash table. Its *hash key* names the field
//!   paths of the element type by which elements are looked up; without
//!   one, elements are hashed by ordinal.
//! - a **map** type ([`MapSchema`]) holds key and value references, hashed
//!   by the key's hash key.
//!
//! Within a state, every record of a type is identified by its *ordinal*, a
//! small non-negative integer; references hold ordinals.
//!
//! # The schema language
//!
//! Schemas have a text form, the language of `.hollow` files that Java's
//! `HollowSchemaParser` reads and `HollowSchema.toString` writes.
//! [`parse_all`] parses a document, [`Schema::parse`] a single schema, and
//! [`Display`](std::fmt::Display) writes a schema back exactly as Java does:
//!
//! ```
//! use hollow_native::schema::{self, FieldType, Schema};
//!
//! let schemas = schema::parse_all(
//!     "Movie @PrimaryKey(id) {
//!          long id;
//!          string title;     // stored in the record
//!          String director;  // a reference to the type String
//!          CastList cast;
//!      }
//!      CastList List<Actor>;
//!      ActorSet Set<Actor> @HashKey(actorId);
//!      AwardsByYear Map<Year, Award> @HashKey(value);",
//! )?;
//!
//! let Schema::Object(movie) = &schemas[0] else { unreachable!() };
//! assert_eq!(movie.primary_key(), Some(&["id".to_string()][..]));
//! assert_eq!(movie.fields()[1].field_type(), &FieldType::String);
//! assert_eq!(movie.fields()[2].field_type().referenced_type(), Some("String"));
//! assert_eq!(schemas[3].to_string(), "AwardsByYear Map<Year,Award> @HashKey(value);");
//! # Ok::<(), schema::ParseError>(())
//! ```
//!
//! Only the lower-case keywords `int`, `long`, `float`, `double`, `boolean`,
//! `string` and `bytes` declare scalar fields; any other field type,
//! `String` included, is a reference to the type of that name. Comments in
//! `//` and `/* */` form are ignored.
//!
//! # The binary form
//!
//! Every blob carries the schemas of its types in a binary form (Java's
//! `HollowSchema.writeTo` and `readFrom`), which [`Schema::write_binary`]
//! and [`Schema::read_binary`] write and read.
//!
//! # Validity
//!
//! Schemas are valid by construction: the constructors ([`ObjectSchema::new`]
//! and the others), the parser and the binary decoder all refuse what
//! Hollow cannot represent, with a [`SchemaError`]. They do not check that
//! referenced types exist, nor that key field paths lead anywhere: that
//! needs the whole data model.
//!
//! # Coming from Java
//!
//! [`Schema`] is `HollowSchema`, with one variant per subclass
//! (`HollowObjectSchema`, `HollowListSchema`, `HollowSetSchema`,
//! `HollowMapSchema`). [`FieldType`] is `HollowObjectSchema.FieldType`, with
//! the referenced type of a reference field inside its `Reference` variant.
//! [`ObjectSchema::common`] and [`ObjectSchema::union`] are
//! `findCommonSchema` and `findUnionSchema`.

use std::fmt;

use crate::encoding::mutf8;

mod binary;
mod evolution;
pub(crate) mod path;
mod text;

#[cfg(test)]
pub(crate) mod generator;

pub use text::{ParseError, ParseErrorKind, parse_all};

/// The kind of a Hollow type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SchemaKind {
    /// Records with named fields.
    Object,
    /// Ordered collections of references.
    List,
    /// Unordered collections of distinct references.
    Set,
    /// Collections of key and value references.
    Map,
}

impl fmt::Display for SchemaKind {
    /// Writes the kind in lower case: `object`, `list`, `set` or `map`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SchemaKind::Object => "object",
            SchemaKind::List => "list",
            SchemaKind::Set => "set",
            SchemaKind::Map => "map",
        })
    }
}

/// The type of an object field (Java's `HollowObjectSchema.FieldType`).
///
/// Every type but [`Reference`](FieldType::Reference) is a scalar stored in
/// the record.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FieldType {
    /// A 32-bit signed integer.
    Int,
    /// A 64-bit signed integer.
    Long,
    /// A boolean.
    Boolean,
    /// A 32-bit IEEE 754 floating-point number.
    Float,
    /// A 64-bit IEEE 754 floating-point number.
    Double,
    /// A string, stored in the record.
    String,
    /// A byte array, stored in the record.
    Bytes,
    /// The ordinal of a record of the named type.
    Reference(String),
}

impl FieldType {
    /// The type a reference field refers to, or `None` for a scalar field.
    pub fn referenced_type(&self) -> Option<&str> {
        match self {
            FieldType::Reference(name) => Some(name),
            _ => None,
        }
    }

    /// The field type a type name in the schema language stands for: one of
    /// the lower-case keywords, or else a reference. The match is
    /// case-sensitive, as in Java: `String` is a reference.
    fn from_text(word: &str) -> FieldType {
        match word {
            "int" => FieldType::Int,
            "long" => FieldType::Long,
            "boolean" => FieldType::Boolean,
            "float" => FieldType::Float,
            "double" => FieldType::Double,
            "string" => FieldType::String,
            "bytes" => FieldType::Bytes,
            _ => FieldType::Reference(word.to_owned()),
        }
    }

    /// The name of the type in Java's enum, which is how blobs name it.
    fn java_name(&self) -> &'static str {
        match self {
            FieldType::Int => "INT",
            FieldType::Long => "LONG",
            FieldType::Boolean => "BOOLEAN",
            FieldType::Float => "FLOAT",
            FieldType::Double => "DOUBLE",
            FieldType::String => "STRING",
            FieldType::Bytes => "BYTES",
            FieldType::Reference(_) => "REFERENCE",
        }
    }
}

impl fmt::Display for FieldType {
    /// Writes the type as the schema language spells it: a lower-case
    /// keyword such as `long`, or the name of the referenced type.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FieldType::Reference(name) => f.write_str(name),
            scalar => f.write_str(&scalar.java_name().to_ascii_lowercase()),
        }
    }
}

/// A field of an object type.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Field {
    name: String,
    field_type: FieldType,
}

impl Field {
    /// A field named `name` of type `field_type`. The name is checked when
    /// the field is given to [`ObjectSchema::new`].
    pub fn new(name: impl Into<String>, field_type: FieldType) -> Field {
        Field {
            name: name.into(),
            field_type,
        }
    }

    /// The field's name, unique within its type.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The field's type.
    pub fn field_type(&self) -> &FieldType {
        &self.field_type
    }
}

/// The schema of a Hollow type, of any kind.
///
/// Its [`Display`](fmt::Display) implementation writes it in the schema
/// language, exactly as Java's `HollowSchema.toString` does: names are
/// written as they are, so a schema whose names hold spaces or punctuation
/// does not parse back ([`parse_all`]), as Java's does not.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Schema {
    /// An object type.
    Object(ObjectSchema),
    /// A list type.
    List(ListSchema),
    /// A set type.
    Set(SetSchema),
    /// A map type.
    Map(MapSchema),
}

impl Schema {
    /// The name of the type, unique within a data model.
    pub fn name(&self) -> &str {
        match self {
            Schema::Object(s) => s.name(),
            Schema::List(s) => s.name(),
            Schema::Set(s) => s.name(),
            Schema::Map(s) => s.name(),
        }
    }

    /// The kind of the type.
    pub fn kind(&self) -> SchemaKind {
        match self {
            Schema::Object(_) => SchemaKind::Object,
            Schema::List(_) => SchemaKind::List,
            Schema::Set(_) => SchemaKind::Set,
            Schema::Map(_) => SchemaKind::Map,
        }
    }

    /// The schema without its primary key or hash key: what a generator
    /// emits for a type whose key it leaves out.
    pub(crate) fn without_key(&self) -> Schema {
        match self {
            Schema::Object(o) => Schema::Object(ObjectSchema {
                primary_key: Vec::new(),
                ..o.clone()
            }),
            Schema::Set(s) => Schema::Set(SetSchema {
                hash_key: Vec::new(),
                ..s.clone()
            }),
            Schema::Map(m) => Schema::Map(MapSchema {
                hash_key: Vec::new(),
                ..m.clone()
            }),
            Schema::List(_) => self.clone(),
        }
    }

    /// An object type without fields named `name`, a name another schema
    /// references (so it is encodable): what a generator emits for a type
    /// the schemas reference but do not hold.
    pub(crate) fn placeholder(name: &str) -> Schema {
        Schema::Object(ObjectSchema {
            name: name.to_owned(),
            fields: Vec::new(),
            primary_key: Vec::new(),
        })
    }

    /// The names of the types the type refers to, in field order (a map's
    /// key type, then its value type), repeated as often as they appear.
    pub(crate) fn referenced_types(&self) -> impl Iterator<Item = &str> {
        let (fields, others): (&[Field], [Option<&str>; 2]) = match self {
            Schema::Object(o) => (o.fields(), [None, None]),
            Schema::List(l) => (&[], [Some(l.element_type()), None]),
            Schema::Set(s) => (&[], [Some(s.element_type()), None]),
            Schema::Map(m) => (&[], [Some(m.key_type()), Some(m.value_type())]),
        };
        fields
            .iter()
            .filter_map(|f| f.field_type().referenced_type())
            .chain(others.into_iter().flatten())
    }
}

/// Java's `HollowSchemaHash`: Hollow's string hash of the schemas' text
/// (their `Display`, Java's `toString`), concatenated in name order. The
/// order is Java's `TreeMap<String, _>`'s, by UTF-16 code units, which
/// differs from `str`'s for names mixing characters U+E000 to U+FFFF with
/// characters above U+FFFF. The producer writes it in the header tag
/// `hollow.schema.hash`; a consumer compares it to detect a schema change.
pub(crate) fn schema_hash<'s>(schemas: impl IntoIterator<Item = &'s Schema>) -> i32 {
    let mut sorted: Vec<&Schema> = schemas.into_iter().collect();
    sorted.sort_by(|a, b| a.name().encode_utf16().cmp(b.name().encode_utf16()));
    let text: String = sorted.iter().map(|s| s.to_string()).collect();
    crate::encoding::hash::hash_string(&text)
}

impl From<ObjectSchema> for Schema {
    fn from(schema: ObjectSchema) -> Schema {
        Schema::Object(schema)
    }
}

impl From<ListSchema> for Schema {
    fn from(schema: ListSchema) -> Schema {
        Schema::List(schema)
    }
}

impl From<SetSchema> for Schema {
    fn from(schema: SetSchema) -> Schema {
        Schema::Set(schema)
    }
}

impl From<MapSchema> for Schema {
    fn from(schema: MapSchema) -> Schema {
        Schema::Map(schema)
    }
}

/// The schema of an object type: its fields, in record order, and its
/// primary key (Java's `HollowObjectSchema`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ObjectSchema {
    name: String,
    fields: Vec<Field>,
    /// Empty for a type without a primary key.
    primary_key: Vec<String>,
}

/// The most fields an object type can have: Java reads the field count of
/// an object schema as a signed 16-bit number.
pub const MAX_FIELDS: usize = i16::MAX as usize;

impl ObjectSchema {
    /// An object schema with the given fields, in record order, and primary
    /// key field paths (none if `primary_key` is empty).
    ///
    /// It returns an error if the name is empty, if a field name is empty or
    /// appears twice, if a reference field names no type, if there are more
    /// than [`MAX_FIELDS`] fields, or if a name or field path is longer than
    /// a blob can hold (65535 bytes of Java's modified UTF-8).
    ///
    /// ```
    /// use hollow_native::schema::{Field, FieldType, ObjectSchema};
    ///
    /// let movie = ObjectSchema::new(
    ///     "Movie",
    ///     vec![
    ///         Field::new("id", FieldType::Long),
    ///         Field::new("title", FieldType::String),
    ///         Field::new("cast", FieldType::Reference("CastList".into())),
    ///     ],
    ///     &["id"],
    /// )?;
    /// assert_eq!(
    ///     movie.to_string(),
    ///     "Movie @PrimaryKey(id) {\n\tlong id;\n\tstring title;\n\tCastList cast;\n}"
    /// );
    ///
    /// let duplicate = vec![Field::new("id", FieldType::Long), Field::new("id", FieldType::Int)];
    /// assert!(ObjectSchema::new("Movie", duplicate, &[]).is_err());
    /// # Ok::<(), hollow_native::schema::SchemaError>(())
    /// ```
    pub fn new(
        name: impl Into<String>,
        fields: Vec<Field>,
        primary_key: &[&str],
    ) -> Result<ObjectSchema, SchemaError> {
        let primary_key = primary_key.iter().map(|&path| path.to_owned()).collect();
        ObjectSchema::from_parts(name.into(), fields, primary_key)
    }

    /// Validates and assembles an object schema.
    pub(crate) fn from_parts(
        name: String,
        fields: Vec<Field>,
        primary_key: Vec<String>,
    ) -> Result<ObjectSchema, SchemaError> {
        check_type_name(&name)?;
        if fields.len() > MAX_FIELDS {
            return Err(SchemaError::TooManyFields {
                schema: name,
                count: fields.len(),
            });
        }
        let mut seen = std::collections::HashSet::with_capacity(fields.len());
        for field in &fields {
            if field.name.is_empty() {
                return Err(SchemaError::EmptyFieldName { schema: name });
            }
            if !seen.insert(field.name.as_str()) {
                return Err(SchemaError::DuplicateField {
                    schema: name,
                    field: field.name.clone(),
                });
            }
            check_encodable(&name, &field.name)?;
            if let FieldType::Reference(target) = &field.field_type {
                if target.is_empty() {
                    return Err(SchemaError::MissingReferencedType {
                        schema: name,
                        field: field.name.clone(),
                    });
                }
                check_encodable(&name, target)?;
            }
        }
        check_paths(&name, &primary_key)?;
        Ok(ObjectSchema {
            name,
            fields,
            primary_key,
        })
    }

    /// The name of the type.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The fields, in record order.
    pub fn fields(&self) -> &[Field] {
        &self.fields
    }

    /// The field paths that identify a record, in key order, or `None` if
    /// the type has no primary key.
    pub fn primary_key(&self) -> Option<&[String]> {
        non_empty(&self.primary_key)
    }
}

/// The schema of a list type (Java's `HollowListSchema`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ListSchema {
    name: String,
    element_type: String,
}

impl ListSchema {
    /// A list type whose elements are records of `element_type`. It returns
    /// an error if a name is empty or longer than a blob can hold.
    pub fn new(
        name: impl Into<String>,
        element_type: impl Into<String>,
    ) -> Result<ListSchema, SchemaError> {
        let (name, element_type) = (name.into(), element_type.into());
        check_type_name(&name)?;
        check_named_type(&name, &element_type, Role::Element)?;
        Ok(ListSchema { name, element_type })
    }

    /// The name of the type.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The type of the elements.
    pub fn element_type(&self) -> &str {
        &self.element_type
    }
}

/// The schema of a set type (Java's `HollowSetSchema`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SetSchema {
    name: String,
    element_type: String,
    /// Empty for a set hashed by element ordinal.
    hash_key: Vec<String>,
}

impl SetSchema {
    /// A set type whose elements are records of `element_type`, hashed by
    /// the given field paths of the element type, or by element ordinal if
    /// `hash_key` is empty. It returns an error if a name is empty or longer
    /// than a blob can hold.
    pub fn new(
        name: impl Into<String>,
        element_type: impl Into<String>,
        hash_key: &[&str],
    ) -> Result<SetSchema, SchemaError> {
        let hash_key = hash_key.iter().map(|&path| path.to_owned()).collect();
        SetSchema::from_parts(name.into(), element_type.into(), hash_key)
    }

    pub(crate) fn from_parts(
        name: String,
        element_type: String,
        hash_key: Vec<String>,
    ) -> Result<SetSchema, SchemaError> {
        check_type_name(&name)?;
        check_named_type(&name, &element_type, Role::Element)?;
        check_paths(&name, &hash_key)?;
        Ok(SetSchema {
            name,
            element_type,
            hash_key,
        })
    }

    /// The name of the type.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The type of the elements.
    pub fn element_type(&self) -> &str {
        &self.element_type
    }

    /// The field paths of the element type by which elements are hashed,
    /// or `None` if they are hashed by ordinal.
    pub fn hash_key(&self) -> Option<&[String]> {
        non_empty(&self.hash_key)
    }
}

/// The schema of a map type (Java's `HollowMapSchema`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct MapSchema {
    name: String,
    key_type: String,
    value_type: String,
    /// Empty for a map hashed by key ordinal.
    hash_key: Vec<String>,
}

impl MapSchema {
    /// A map type from records of `key_type` to records of `value_type`,
    /// with keys hashed by the given field paths of the key type, or by key
    /// ordinal if `hash_key` is empty. It returns an error if a name is
    /// empty or longer than a blob can hold.
    ///
    /// ```
    /// use hollow_native::schema::MapSchema;
    ///
    /// let by_country = MapSchema::new("ReleaseDateByCountry", "Country", "Date", &["code"])?;
    /// assert_eq!(by_country.to_string(), "ReleaseDateByCountry Map<Country,Date> @HashKey(code);");
    /// # Ok::<(), hollow_native::schema::SchemaError>(())
    /// ```
    pub fn new(
        name: impl Into<String>,
        key_type: impl Into<String>,
        value_type: impl Into<String>,
        hash_key: &[&str],
    ) -> Result<MapSchema, SchemaError> {
        let hash_key = hash_key.iter().map(|&path| path.to_owned()).collect();
        MapSchema::from_parts(name.into(), key_type.into(), value_type.into(), hash_key)
    }

    pub(crate) fn from_parts(
        name: String,
        key_type: String,
        value_type: String,
        hash_key: Vec<String>,
    ) -> Result<MapSchema, SchemaError> {
        check_type_name(&name)?;
        check_named_type(&name, &key_type, Role::Key)?;
        check_named_type(&name, &value_type, Role::Value)?;
        check_paths(&name, &hash_key)?;
        Ok(MapSchema {
            name,
            key_type,
            value_type,
            hash_key,
        })
    }

    /// The name of the type.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The type of the keys.
    pub fn key_type(&self) -> &str {
        &self.key_type
    }

    /// The type of the values.
    pub fn value_type(&self) -> &str {
        &self.value_type
    }

    /// The field paths of the key type by which keys are hashed, or `None`
    /// if they are hashed by ordinal.
    pub fn hash_key(&self) -> Option<&[String]> {
        non_empty(&self.hash_key)
    }
}

fn non_empty(paths: &[String]) -> Option<&[String]> {
    if paths.is_empty() { None } else { Some(paths) }
}

/// What a type named by a collection schema is to it.
#[derive(Clone, Copy)]
enum Role {
    Element,
    Key,
    Value,
}

fn check_type_name(name: &str) -> Result<(), SchemaError> {
    if name.is_empty() {
        return Err(SchemaError::EmptyName);
    }
    check_encodable(name, name)
}

fn check_named_type(schema: &str, target: &str, role: Role) -> Result<(), SchemaError> {
    if target.is_empty() {
        let schema = schema.to_owned();
        return Err(match role {
            Role::Element => SchemaError::MissingElementType { schema },
            Role::Key => SchemaError::MissingKeyType { schema },
            Role::Value => SchemaError::MissingValueType { schema },
        });
    }
    check_encodable(schema, target)
}

fn check_paths(schema: &str, paths: &[String]) -> Result<(), SchemaError> {
    paths
        .iter()
        .try_for_each(|path| check_encodable(schema, path))
}

/// Checks that `s`, a name in the schema `schema`, fits the length prefix
/// Java writes strings with.
fn check_encodable(schema: &str, s: &str) -> Result<(), SchemaError> {
    // Modified UTF-8 takes at most twice the bytes of UTF-8 (U+0000 takes
    // two bytes instead of one), so a short string always fits.
    if s.len() <= mutf8::MAX_LEN / 2 || mutf8::encoded_len(s) <= mutf8::MAX_LEN {
        Ok(())
    } else {
        Err(SchemaError::NameTooLong {
            schema: truncated(schema),
        })
    }
}

/// A short prefix of a possibly huge name, for an error message.
fn truncated(name: &str) -> String {
    match name.char_indices().nth(64) {
        Some((end, _)) => format!("{}...", &name[..end]),
        None => name.to_owned(),
    }
}

/// Why a schema is not well formed, or why two object schemas cannot be
/// combined.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SchemaError {
    /// The type has an empty name.
    EmptyName,
    /// A field of the object type `schema` has an empty name.
    EmptyFieldName {
        /// The type's name.
        schema: String,
    },
    /// The object type `schema` has two fields named `field`.
    DuplicateField {
        /// The type's name.
        schema: String,
        /// The repeated field name.
        field: String,
    },
    /// The reference field `field` of `schema` names no type.
    MissingReferencedType {
        /// The type's name.
        schema: String,
        /// The field's name.
        field: String,
    },
    /// The list or set type `schema` names no element type.
    MissingElementType {
        /// The type's name.
        schema: String,
    },
    /// The map type `schema` names no key type.
    MissingKeyType {
        /// The type's name.
        schema: String,
    },
    /// The map type `schema` names no value type.
    MissingValueType {
        /// The type's name.
        schema: String,
    },
    /// The object type `schema` has more than [`MAX_FIELDS`] fields.
    TooManyFields {
        /// The type's name.
        schema: String,
        /// Its number of fields.
        count: usize,
    },
    /// A name or field path in `schema` (the type's name, cut short if it is
    /// the long one) is longer than the 65535 bytes of Java's modified UTF-8
    /// a blob can hold.
    NameTooLong {
        /// The type's name.
        schema: String,
    },
    /// Two object schemas to combine describe different types.
    DifferentTypes {
        /// The first type's name.
        left: String,
        /// The second type's name.
        right: String,
    },
    /// Two object schemas to combine have a field of the same name with
    /// different types (Java's `IncompatibleSchemaException`).
    IncompatibleField {
        /// The type's name.
        schema: String,
        /// The field's name.
        field: String,
        /// The field's type in the first schema.
        left: FieldType,
        /// The field's type in the second schema.
        right: FieldType,
    },
}

impl fmt::Display for SchemaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SchemaError::EmptyName => f.write_str("a hollow type name is required"),
            SchemaError::EmptyFieldName { schema } => {
                write!(f, "object schema {schema} has a field with an empty name")
            }
            SchemaError::DuplicateField { schema, field } => {
                write!(f, "object schema {schema} has two fields named {field}")
            }
            SchemaError::MissingReferencedType { schema, field } => {
                write!(f, "reference field {schema}.{field} names no type")
            }
            SchemaError::MissingElementType { schema } => {
                write!(f, "collection schema {schema} names no element type")
            }
            SchemaError::MissingKeyType { schema } => {
                write!(f, "map schema {schema} names no key type")
            }
            SchemaError::MissingValueType { schema } => {
                write!(f, "map schema {schema} names no value type")
            }
            SchemaError::TooManyFields { schema, count } => {
                write!(
                    f,
                    "object schema {schema} has {count} fields, more than {MAX_FIELDS}"
                )
            }
            SchemaError::NameTooLong { schema } => write!(
                f,
                "schema {schema} has a name longer than 65535 bytes of modified UTF-8"
            ),
            SchemaError::DifferentTypes { left, right } => {
                write!(
                    f,
                    "cannot combine the schemas of different types {left} and {right}"
                )
            }
            SchemaError::IncompatibleField {
                schema,
                field,
                left,
                right,
            } => {
                write!(
                    f,
                    "field {schema}.{field} is {left} in one schema and {right} in the other"
                )
            }
        }
    }
}

impl std::error::Error for SchemaError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constructors_refuse_malformed_schemas() {
        let long = |t| Field::new("f", t);
        let cases: Vec<(Result<Schema, SchemaError>, SchemaError)> = vec![
            (
                ObjectSchema::new("", vec![], &[]).map(Schema::from),
                SchemaError::EmptyName,
            ),
            (
                ObjectSchema::new("A", vec![long(FieldType::Long), long(FieldType::Int)], &[])
                    .map(Schema::from),
                SchemaError::DuplicateField {
                    schema: "A".into(),
                    field: "f".into(),
                },
            ),
            (
                ObjectSchema::new("A", vec![Field::new("", FieldType::Int)], &[]).map(Schema::from),
                SchemaError::EmptyFieldName { schema: "A".into() },
            ),
            (
                ObjectSchema::new("A", vec![long(FieldType::Reference(String::new()))], &[])
                    .map(Schema::from),
                SchemaError::MissingReferencedType {
                    schema: "A".into(),
                    field: "f".into(),
                },
            ),
            (
                ListSchema::new("L", "").map(Schema::from),
                SchemaError::MissingElementType { schema: "L".into() },
            ),
            (
                SetSchema::new("S", "", &[]).map(Schema::from),
                SchemaError::MissingElementType { schema: "S".into() },
            ),
            (
                MapSchema::new("M", "", "V", &[]).map(Schema::from),
                SchemaError::MissingKeyType { schema: "M".into() },
            ),
            (
                MapSchema::new("M", "K", "", &[]).map(Schema::from),
                SchemaError::MissingValueType { schema: "M".into() },
            ),
            (
                ListSchema::new("L", "x".repeat(65_536)).map(Schema::from),
                SchemaError::NameTooLong { schema: "L".into() },
            ),
        ];
        for (got, want) in cases {
            assert_eq!(got, Err(want));
        }
        let many: Vec<Field> = (0..=MAX_FIELDS)
            .map(|i| Field::new(format!("f{i}"), FieldType::Int))
            .collect();
        assert!(matches!(
            ObjectSchema::new("A", many, &[]),
            Err(SchemaError::TooManyFields { count: 32_768, .. })
        ));
    }

    /// A name of 65535 bytes is written by Java; one byte more is not.
    #[test]
    fn longest_names_fit_modified_utf8() {
        assert!(ListSchema::new("x".repeat(65_535), "E").is_ok());
        assert!(ListSchema::new("x".repeat(65_536), "E").is_err());
        // U+0000 takes two bytes in modified UTF-8 but one in UTF-8.
        assert!(ListSchema::new("\0".repeat(32_767), "E").is_ok());
        assert!(ListSchema::new("\0".repeat(32_768), "E").is_err());
        assert!(SetSchema::new("S", "E", &[&"p".repeat(65_536)]).is_err());
    }

    #[test]
    fn empty_keys_mean_no_key() {
        let set = SetSchema::new("S", "E", &[]).unwrap();
        assert_eq!(set.hash_key(), None);
        let object = ObjectSchema::new("O", vec![], &[]).unwrap();
        assert_eq!(object.primary_key(), None);
        let map = MapSchema::new("M", "K", "V", &["a", "b.c"]).unwrap();
        assert_eq!(
            map.hash_key(),
            Some(&["a".to_owned(), "b.c".to_owned()][..])
        );
    }

    #[test]
    fn field_types_print_as_the_schema_language_spells_them() {
        let cases = [
            (FieldType::Int, "int"),
            (FieldType::Long, "long"),
            (FieldType::Boolean, "boolean"),
            (FieldType::Float, "float"),
            (FieldType::Double, "double"),
            (FieldType::String, "string"),
            (FieldType::Bytes, "bytes"),
            (FieldType::Reference("String".into()), "String"),
        ];
        for (field_type, text) in cases {
            assert_eq!(field_type.to_string(), text);
            assert_eq!(FieldType::from_text(text), field_type);
        }
    }
}
