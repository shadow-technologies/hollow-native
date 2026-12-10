// SPDX-License-Identifier: Apache-2.0

// Package keypath resolves the field paths of primary keys and set/map hash
// keys the way Java's FieldPaths.createFieldPathForPrimaryKey does.
package keypath

import (
	"errors"
	"fmt"
	"strings"

	"github.com/shadow-technologies/hollow-native/go/schema"
)

// ErrNotBindable reports a path through a type the schemas do not hold. Java
// then has no key deriver for the set or map.
var ErrNotBindable = errors.New("key field path cannot be bound")

// Step is one field of a resolved path: the object type it is read from and
// the field's position in that type's schema.
type Step struct {
	Type  string
	Field int
}

// Resolve binds a key field path starting at typeName. A path that ends at
// a reference is expanded (unless it ends in "!") into the only field of a
// single-field type, or into the referenced type's single-field primary key.
// It returns the steps and the type of the field the path ends at.
func Resolve(lookup func(name string) (schema.Schema, bool), typeName, path string) ([]Step, schema.FieldType, error) {
	autoExpand := !strings.HasSuffix(path, "!")
	path = strings.TrimSuffix(path, "!")
	var segments []string
	if path != "" {
		segments = strings.Split(path, ".")
	}
	if len(segments) == 0 {
		return nil, "", fmt.Errorf("key %s: empty field path", typeName)
	}
	var steps []Step
	segmentType := typeName
	var last schema.Field
	for i, segment := range segments {
		s, ok := lookup(segmentType)
		if !ok {
			return nil, "", ErrNotBindable
		}
		if s.Kind != schema.ObjectKind {
			return nil, "", fmt.Errorf("key %s.%s: %s is not an object type", typeName, path, segmentType)
		}
		idx := -1
		for j := range s.Fields {
			if s.Fields[j].Name == segment {
				idx = j
				break
			}
		}
		if idx < 0 {
			return nil, "", fmt.Errorf("key %s.%s: type %s has no field %s", typeName, path, segmentType, segment)
		}
		steps = append(steps, Step{Type: segmentType, Field: idx})
		last = s.Fields[idx]
		segmentType = last.ReferencedType
		if i < len(segments)-1 && last.Type != schema.Reference {
			return nil, "", fmt.Errorf("key %s.%s: field %s is not a reference", typeName, path, segment)
		}
	}
	for autoExpand && last.Type == schema.Reference {
		s, ok := lookup(segmentType)
		if !ok {
			return nil, "", ErrNotBindable
		}
		if s.Kind != schema.ObjectKind {
			return nil, "", fmt.Errorf("key %s.%s: cannot expand into %s", typeName, path, segmentType)
		}
		switch {
		case len(s.Fields) == 1:
			steps = append(steps, Step{Type: segmentType, Field: 0})
			last = s.Fields[0]
			segmentType = last.ReferencedType
		case len(s.PrimaryKey) == 1:
			expanded, typ, err := Resolve(lookup, segmentType, s.PrimaryKey[0])
			if err != nil {
				return nil, "", err
			}
			return append(steps, expanded...), typ, nil
		default:
			return nil, "", fmt.Errorf("key %s.%s: cannot expand into %s", typeName, path, segmentType)
		}
	}
	return steps, last.Type, nil
}
