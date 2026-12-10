// SPDX-License-Identifier: Apache-2.0

package validation

import (
	"context"
	"errors"
	"fmt"

	"github.com/shadow-technologies/hollow-native/go/index"
	"github.com/shadow-technologies/hollow-native/go/internal/javafmt"
	"github.com/shadow-technologies/hollow-native/go/producer"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// ObjectModificationValidator runs a filter on every record of a type that
// a cycle modified, with the record's previous version and its new one,
// and fails the cycle at the first pair the filter rejects (Java's
// ObjectModificationValidator). A record is modified when the previous
// state has a record with its primary key that the new state does not
// have; records only added or only removed are not filtered. The type
// must declare a primary key.
//
// A is the API a record is read through (a generated API, say) and T the
// record handle: api makes the API of a state, and object the handle of
// an ordinal. The previous version is read from the previous state
// (producer.ReadState.Previous), the new one from the new state.
//
// With a generated API, api is the generated New<API> function and object
// its record method expression, such as (*movieapi.MovieAPI).Movie; see
// the example.
type ObjectModificationValidator[A, T any] struct {
	typeName string
	filter   func(old, new T) bool
	api      func(read.Engine) A
	object   func(api A, ordinal int32) T
}

// NewObjectModificationValidator returns a validator running filter on the
// modified records of typeName.
func NewObjectModificationValidator[A, T any](typeName string, filter func(old, new T) bool,
	api func(read.Engine) A, object func(api A, ordinal int32) T) *ObjectModificationValidator[A, T] {
	return &ObjectModificationValidator[A, T]{typeName: typeName, filter: filter, api: api, object: object}
}

// Name returns Java's name of the validator for the type.
func (v *ObjectModificationValidator[A, T]) Name() string {
	return "ObjectModificationValidator_" + v.typeName
}

// Validate runs the filter on the records the cycle modified.
func (v *ObjectModificationValidator[A, T]) Validate(_ context.Context, state *producer.ReadState) producer.ValidationResult {
	b := producer.NewValidationResult(v.Name()).Detail(detailTypeName, v.typeName)
	t, ok := state.Engine.Type(v.typeName)
	switch {
	case !ok:
		return b.Failed("Cannot execute ObjectModificationValidator on missing type " + v.typeName)
	case t.Schema.Kind != schema.ObjectKind:
		return b.Failed("Cannot execute ObjectModificationValidator on type " + v.typeName +
			" because it is not a HollowObjectSchema - it is a " + javaSchemaType(t.Schema.Kind))
	}
	previousOrdinals := state.PreviousOrdinals(v.typeName)
	if count(previousOrdinals) == 0 {
		return b.Detail(detailSkipped, true).Passed("Nothing to do because previous cycle has no " + v.typeName)
	}
	removedAndModified := andNot(previousOrdinals, state.PopulatedOrdinals(v.typeName))
	if count(removedAndModified) == 0 {
		return b.Detail(detailSkipped, true).Passed("Nothing to do because " + v.typeName + " has no removals or modifications")
	}
	if v.filter == nil || v.api == nil || v.object == nil {
		return b.Error(errors.New("ObjectModificationValidator for type " + v.typeName + " needs a filter, an api and an object function"))
	}
	key := t.Schema.PrimaryKey
	if len(key) == 0 {
		return b.Error(fmt.Errorf("ObjectModificationValidator: type %s declares no primary key", v.typeName))
	}
	previous, _ := state.Previous()
	// The new state's records by key, and the keys of the records the
	// cycle removed (some of which it re-added, modified), read from the
	// previous state.
	current, err := index.NewUniqueKey(*state.Engine, v.typeName, key...)
	if err != nil {
		return thrown(v, err)
	}
	removedKeys, err := keysOf(*previous, v.typeName, key, removedAndModified)
	if err != nil {
		return thrown(v, err)
	}
	var oldAPI, newAPI A
	var haveAPIs bool
	for from := range read.PopulatedOrdinals(removedAndModified) {
		candidate, ok := removedKeys.RecordKey(from)
		if !ok {
			continue
		}
		if err := current.CheckKey(candidate...); err != nil {
			// Java's getMatchingOrdinal throws for it: the record cannot
			// be matched, and is not passed over unfiltered.
			return thrown(v, fmt.Errorf("cannot look up the key %s of a removed or modified record in the new state: %w", javafmt.Array(candidate), err))
		}
		to, ok := current.Find(candidate...)
		if !ok {
			continue
		}
		if !haveAPIs {
			oldAPI, newAPI, haveAPIs = v.api(*previous), v.api(*state.Engine), true
		}
		if !v.filter(v.object(oldAPI, from), v.object(newAPI, to)) {
			return b.Detail("candidateKey", javafmt.Array(candidate)).
				Detail("fromOrdinal", from).
				Detail("toOrdinal", to).
				Failed("Validation failed for candidate key")
		}
	}
	return b.Passed()
}

// javaSchemaType is the name of Java's SchemaType constant for a kind.
func javaSchemaType(k schema.Kind) string {
	switch k {
	case schema.ObjectKind:
		return "OBJECT"
	case schema.ListKind:
		return "LIST"
	case schema.SetKind:
		return "SET"
	case schema.MapKind:
		return "MAP"
	}
	return fmt.Sprint(k)
}
