// SPDX-License-Identifier: Apache-2.0

//! Combining two versions of an object schema, as delta application and a
//! producer restoring from a state written with another data model need.

use std::collections::HashMap;

use super::{Field, ObjectSchema, SchemaError};

impl ObjectSchema {
    /// The schema of the fields `self` and `other` have in common, in
    /// `self`'s order (Java's `HollowObjectSchema.findCommonSchema`): what a
    /// consumer that knows one version of a type reads from a blob written
    /// with the other.
    ///
    /// The primary key is `self`'s if `other` has the same one, and none
    /// otherwise. It returns an error if the schemas are of different types
    /// or a field they share has a different type in each.
    ///
    /// ```
    /// use hollow_native::schema::{ObjectSchema, Schema};
    ///
    /// let Schema::Object(v1) = Schema::parse("Movie { long id; string title; }")? else { panic!() };
    /// let Schema::Object(v2) = Schema::parse("Movie { long id; int year; string title; }")? else { panic!() };
    /// assert_eq!(v2.common(&v1)?.to_string(), "Movie {\n\tlong id;\n\tstring title;\n}");
    /// assert_eq!(v1.union(&v2)?.to_string(), "Movie {\n\tlong id;\n\tstring title;\n\tint year;\n}");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn common(&self, other: &ObjectSchema) -> Result<ObjectSchema, SchemaError> {
        self.check_same_type(other)?;
        let theirs = other.fields_by_name();
        let mut fields = Vec::new();
        for field in self.fields() {
            if let Some(their) = theirs.get(field.name()) {
                self.check_compatible(field, their)?;
                fields.push(field.clone());
            }
        }
        self.combined(fields, other)
    }

    /// The schema with `self`'s fields followed by the fields only `other`
    /// has (Java's `HollowObjectSchema.findUnionSchema`): what a producer
    /// restoring from a state written with `other` keeps.
    ///
    /// The primary key is `self`'s if `other` has the same one, and none
    /// otherwise. It returns an error in the cases [`common`](Self::common)
    /// does; Java does not check that shared fields have the same type here,
    /// and silently keeps `self`'s.
    pub fn union(&self, other: &ObjectSchema) -> Result<ObjectSchema, SchemaError> {
        self.check_same_type(other)?;
        let ours = self.fields_by_name();
        let mut fields = self.fields().to_vec();
        for field in other.fields() {
            match ours.get(field.name()) {
                Some(our) => self.check_compatible(our, field)?,
                None => fields.push(field.clone()),
            }
        }
        self.combined(fields, other)
    }

    fn fields_by_name(&self) -> HashMap<&str, &Field> {
        self.fields()
            .iter()
            .map(|field| (field.name(), field))
            .collect()
    }

    fn check_same_type(&self, other: &ObjectSchema) -> Result<(), SchemaError> {
        if self.name() == other.name() {
            Ok(())
        } else {
            Err(SchemaError::DifferentTypes {
                left: self.name().to_owned(),
                right: other.name().to_owned(),
            })
        }
    }

    fn check_compatible(&self, ours: &Field, theirs: &Field) -> Result<(), SchemaError> {
        if ours.field_type() == theirs.field_type() {
            Ok(())
        } else {
            Err(SchemaError::IncompatibleField {
                schema: self.name().to_owned(),
                field: ours.name().to_owned(),
                left: ours.field_type().clone(),
                right: theirs.field_type().clone(),
            })
        }
    }

    fn combined(
        &self,
        fields: Vec<Field>,
        other: &ObjectSchema,
    ) -> Result<ObjectSchema, SchemaError> {
        let primary_key = if self.primary_key == other.primary_key {
            self.primary_key.clone()
        } else {
            Vec::new()
        };
        ObjectSchema::from_parts(self.name.clone(), fields, primary_key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{FieldType, Schema};

    fn object(text: &str) -> ObjectSchema {
        match Schema::parse(text) {
            Ok(Schema::Object(object)) => object,
            other => panic!("{text}: {other:?}"),
        }
    }

    /// Java keeps the fields of the first schema that the second has, in the
    /// first's order, and the primary key only if both have it.
    #[test]
    fn common_is_java_field_intersection() {
        let a = object("Movie @PrimaryKey(id) { long id; string title; Person director; }");
        let b = object("Movie @PrimaryKey(id) { Person director; int rating; long id; }");
        assert_eq!(
            a.common(&b).unwrap().to_string(),
            "Movie @PrimaryKey(id) {\n\tlong id;\n\tPerson director;\n}"
        );
        let c = object("Movie @PrimaryKey(id, director) { long id; }");
        assert_eq!(a.common(&c).unwrap().to_string(), "Movie {\n\tlong id;\n}");
    }

    #[test]
    fn union_appends_fields_only_the_second_has() {
        let a = object("Movie @PrimaryKey(id) { long id; string title; }");
        let b = object("Movie @PrimaryKey(id) { int rating; long id; }");
        assert_eq!(
            a.union(&b).unwrap().to_string(),
            "Movie @PrimaryKey(id) {\n\tlong id;\n\tstring title;\n\tint rating;\n}"
        );
    }

    #[test]
    fn incompatible_schemas_are_refused() {
        let a = object("Movie { long id; String title; }");
        let b = object("Movie { long id; string title; }");
        let want = SchemaError::IncompatibleField {
            schema: "Movie".into(),
            field: "title".into(),
            left: FieldType::Reference("String".into()),
            right: FieldType::String,
        };
        assert_eq!(a.common(&b), Err(want.clone()));
        assert_eq!(a.union(&b), Err(want));
        assert_eq!(
            a.common(&b).unwrap_err().to_string(),
            "field Movie.title is String in one schema and string in the other"
        );
        let other = object("Show { long id; }");
        assert!(matches!(
            a.common(&other),
            Err(SchemaError::DifferentTypes { .. })
        ));
        assert!(matches!(
            a.union(&other),
            Err(SchemaError::DifferentTypes { .. })
        ));
    }
}
