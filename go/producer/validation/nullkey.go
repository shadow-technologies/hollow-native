// SPDX-License-Identifier: Apache-2.0

package validation

import (
	"cmp"
	"context"
	"fmt"
	"math"
	"slices"
	"strings"

	"github.com/shadow-technologies/hollow-native/go/internal/javafmt"
	"github.com/shadow-technologies/hollow-native/go/internal/keypath"
	"github.com/shadow-technologies/hollow-native/go/producer"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// MaxDisplayedNullKeys is the most records with a null primary key field a
// NullPrimaryKeyFieldValidator lists.
const MaxDisplayedNullKeys = 100

const (
	nullPrimaryKeyFieldName = "com.netflix.hollow.api.producer.validation.NullPrimaryKeyFieldValidator"

	nullPrimaryKeysFoundMsg = "Null primary key fields found for type %s. Primary Key in schema is %s. " +
		"Null records: [%s]"
	nullPKNoPrimaryKeyMsg = "NullPrimaryKeyFieldValidator defined but unable to find primary key for data type %s. " +
		"Please check schema definition."
	nullPKNoSchemaFoundMsg = "NullPrimaryKeyFieldValidator defined for data type %s but schema not found. " +
		"Please check that the HollowProducer is initialized with " +
		"the data type's schema (see initializeDataModel)"
	nullPKNotAnObjectMsg = "NullPrimaryKeyFieldValidator is defined but schema type of %s is not Object. " +
		"This validation cannot be done."
)

// NullPrimaryKeyFieldValidator fails a cycle when a record of a type has a
// null in a field of its primary key (Java's NullPrimaryKeyFieldValidator):
// a null value, or a null reference on the way to the field. Such a record
// cannot be found by its key, and a key path through a null reference
// cannot be indexed at all. Up to MaxDisplayedNullKeys of them are listed,
// with their ordinals and keys.
//
// Validation fails when the type is missing, is not an object type or
// declares no primary key.
type NullPrimaryKeyFieldValidator struct {
	typeName string
}

// NewNullPrimaryKeyFieldValidator returns a validator of the records of
// typeName, keyed by the primary key its schema declares.
func NewNullPrimaryKeyFieldValidator(typeName string) *NullPrimaryKeyFieldValidator {
	return &NullPrimaryKeyFieldValidator{typeName: typeName}
}

// NewNullPrimaryKeyFieldValidatorForStruct returns a validator for the type
// a struct maps to (see write.StructSchemas). It fails when the struct
// declares no primary key, as Java's constructor fails for a class without
// @HollowPrimaryKey.
func NewNullPrimaryKeyFieldValidatorForStruct(prototype any) (*NullPrimaryKeyFieldValidator, error) {
	s, err := write.StructSchema(prototype)
	if err != nil {
		return nil, fmt.Errorf("null primary key field validator: %w", err)
	}
	if len(s.PrimaryKey) == 0 {
		return nil, fmt.Errorf("null primary key field validator: struct %T declares no primary key (tag a field `hollow:\",key\"`)", prototype)
	}
	return NewNullPrimaryKeyFieldValidator(s.Name), nil
}

// Name returns Java's name of the validator for the type.
func (v *NullPrimaryKeyFieldValidator) Name() string {
	return nullPrimaryKeyFieldName + "_" + v.typeName
}

// Validate looks for records with a null primary key field.
func (v *NullPrimaryKeyFieldValidator) Validate(_ context.Context, state *producer.ReadState) producer.ValidationResult {
	b := producer.NewValidationResult(v.Name()).Detail(detailTypeName, v.typeName)
	t, ok := state.Engine.Type(v.typeName)
	switch {
	case !ok:
		return b.Failed(fmt.Sprintf(nullPKNoSchemaFoundMsg, v.typeName))
	case t.Schema.Kind != schema.ObjectKind:
		return b.Failed(fmt.Sprintf(nullPKNotAnObjectMsg, v.typeName))
	case len(t.Schema.PrimaryKey) == 0:
		return b.Failed(fmt.Sprintf(nullPKNoPrimaryKeyMsg, v.typeName))
	}
	fieldPaths := "[" + strings.Join(t.Schema.PrimaryKey, ", ") + "]"
	b.Detail(detailFieldPaths, fieldPaths)

	paths := make([]keyFieldPath, len(t.Schema.PrimaryKey))
	for i, p := range t.Schema.PrimaryKey {
		var err error
		if paths[i], err = resolveKeyFieldPath(*state.Engine, v.typeName, p); err != nil {
			return thrown(v, err)
		}
	}
	var nulls []nullKey
	key := make([]any, len(paths))
	for ordinal := range read.PopulatedOrdinals(t.Object.Populated) {
		hasNull := false
		for i, p := range paths {
			key[i] = p.value(ordinal)
			hasNull = hasNull || key[i] == nil
		}
		if hasNull {
			nulls = append(nulls, nullKey{ordinal, slices.Clone(key)})
		}
	}
	if len(nulls) > 0 {
		return b.Failed(fmt.Sprintf(nullPrimaryKeysFoundMsg, v.typeName, fieldPaths, nullKeysString(nulls)))
	}
	return b.Passed(v.Name() + "no records with null primary key fields")
}

type nullKey struct {
	ordinal int32
	key     []any
}

// nullKeysString lists the records as Java does: in the iteration order of
// the HashMap<Integer, Object[]> Java collects them in, keyed by ordinal,
// at most MaxDisplayedNullKeys of them. (Java's order differs only for a
// map bucket holding eight or more ordinals, which it turns into a tree.)
func nullKeysString(nulls []nullKey) string {
	capacity := int64(16) // HashMap's default, doubled while over 3/4 full
	for int64(len(nulls)) > capacity*3/4 {
		capacity *= 2
	}
	bucket := func(ordinal int32) int64 {
		h := uint32(ordinal)
		return int64(h^h>>16) & (capacity - 1)
	}
	slices.SortStableFunc(nulls, func(a, b nullKey) int { return cmp.Compare(bucket(a.ordinal), bucket(b.ordinal)) })
	shown := nulls[:min(len(nulls), MaxDisplayedNullKeys)]
	parts := make([]string, len(shown))
	for i, n := range shown {
		parts[i] = fmt.Sprintf("(ordinal=%d, key=%s)", n.ordinal, javafmt.Array(n.key))
	}
	s := strings.Join(parts, ", ")
	if len(nulls) > MaxDisplayedNullKeys {
		s = fmt.Sprintf("%s ... (showing %d of %d null keys)", s, MaxDisplayedNullKeys, len(nulls))
	}
	return s
}

// keyFieldPath reads a primary key field path of a type's records.
type keyFieldPath struct {
	steps []*read.ObjectState // the object type read at each step
	index []int               // the field read at each step
	kind  schema.FieldType    // the type of the last field
}

// resolveKeyFieldPath binds a primary key field path as Java's
// PrimaryKey.getFieldPathIndex does, expanding a path that ends at a
// reference.
func resolveKeyFieldPath(engine read.Engine, typeName, path string) (keyFieldPath, error) {
	lookup := func(name string) (schema.Schema, bool) {
		t, ok := engine.Type(name)
		return t.Schema, ok
	}
	steps, kind, err := keypath.Resolve(lookup, typeName, path)
	if err != nil {
		return keyFieldPath{}, fmt.Errorf("primary key %s.%s: %w", typeName, path, err)
	}
	p := keyFieldPath{kind: kind}
	for _, s := range steps {
		t, ok := engine.Type(s.Type)
		if !ok || t.Object == nil {
			return keyFieldPath{}, fmt.Errorf("primary key %s.%s: object type %s not found", typeName, path, s.Type)
		}
		p.steps = append(p.steps, t.Object)
		p.index = append(p.index, s.Field)
	}
	return p, nil
}

// value reads the field of the record at ordinal, as Java's
// HollowReadFieldUtils.fieldValueObject does: nil for a null, for the
// values Hollow reads nulls as (math.MinInt32, math.MinInt64, NaN, ordinal
// -1), and for a null reference on the way.
func (p keyFieldPath) value(ordinal int32) any {
	last := len(p.steps) - 1
	for i := range last {
		next, ok := p.steps[i].ReadOrdinalByIndex(ordinal, p.index[i])
		if !ok || next < 0 {
			return nil
		}
		ordinal = next
	}
	s, f := p.steps[last], p.index[last]
	switch p.kind {
	case schema.Boolean:
		if v, ok := s.ReadBoolByIndex(ordinal, f); ok {
			return v
		}
	case schema.Bytes:
		if v, ok := s.ReadBytesByIndex(ordinal, f); ok {
			return v
		}
	case schema.String:
		if v, ok := s.ReadStringByIndex(ordinal, f); ok {
			return v
		}
	case schema.Double:
		if v, ok := s.ReadDoubleByIndex(ordinal, f); ok && !math.IsNaN(v) {
			return v
		}
	case schema.Float:
		if v, ok := s.ReadFloatByIndex(ordinal, f); ok && v == v {
			return v
		}
	case schema.Int:
		if v, ok := s.ReadIntByIndex(ordinal, f); ok && v != math.MinInt32 {
			return v
		}
	case schema.Long:
		if v, ok := s.ReadLongByIndex(ordinal, f); ok && v != math.MinInt64 {
			return v
		}
	case schema.Reference:
		if v, ok := s.ReadOrdinalByIndex(ordinal, f); ok && v >= 0 {
			return v
		}
	}
	return nil
}
