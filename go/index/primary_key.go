// SPDX-License-Identifier: Apache-2.0

package index

import (
	"fmt"

	"github.com/shadow-technologies/hollow-native/go/read"
)

// PrimaryKey is a UniqueKey on the primary key declared by a type's schema
// (Java's HollowPrimaryKeyIndex built from a PrimaryKey).
type PrimaryKey struct {
	*UniqueKey
}

// NewPrimaryKey indexes the records of typeName by the primary key its
// schema declares. It returns an error when the type is not an object type
// of engine or declares no primary key, and otherwise in the cases
// [NewUniqueKey] does.
func NewPrimaryKey(engine read.Engine, typeName string) (*PrimaryKey, error) {
	typ, ok := engine.Type(typeName)
	if !ok || typ.Object == nil {
		return nil, fmt.Errorf("object type %s not found", typeName)
	}
	if len(typ.Schema.PrimaryKey) == 0 {
		return nil, fmt.Errorf("type %s has no primary key", typeName)
	}
	unique, err := NewUniqueKey(engine, typeName, typ.Schema.PrimaryKey...)
	if err != nil {
		return nil, err
	}
	return &PrimaryKey{UniqueKey: unique}, nil
}
