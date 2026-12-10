// SPDX-License-Identifier: Apache-2.0

package traverse

import (
	"fmt"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// VisitFunc is called for each record a walk reaches, with its type and
// ordinal. It returns whether the walk should continue into the records this
// one references; returning false skips them (unless another path reaches
// them) but does not end the walk.
type VisitFunc func(typeName string, ordinal int32) bool

// References visits the record at ordinal of typeName and, depth first,
// every record reachable from it, each once, in the order of its fields and
// elements: a record shared by several referrers is visited the first time
// it is reached. Null references are skipped. References does not check that
// the ordinals it follows hold records, and visits a type the engine does not
// hold (a type filtered out) without descending into it.
func References(engine read.Engine, typeName string, ordinal int32, visit VisitFunc) {
	seen := map[string]struct{}{}
	walk(engine, typeName, ordinal, visit, seen)
}

func walk(engine read.Engine, typeName string, ordinal int32, visit VisitFunc, seen map[string]struct{}) {
	key := fmt.Sprintf("%s/%d", typeName, ordinal)
	if _, ok := seen[key]; ok {
		return
	}
	seen[key] = struct{}{}
	if !visit(typeName, ordinal) {
		return
	}
	typ, ok := engine.Type(typeName)
	if !ok {
		return
	}
	switch {
	case typ.Object != nil:
		walkObject(engine, typ, ordinal, visit, seen)
	case typ.List != nil:
		for _, child := range typ.List.Elements(ordinal) {
			walk(engine, typ.Schema.Element, child, visit, seen)
		}
	case typ.Set != nil:
		for _, child := range typ.Set.Elements(ordinal) {
			walk(engine, typ.Schema.Element, child, visit, seen)
		}
	case typ.Map != nil:
		for _, entry := range typ.Map.Entries(ordinal) {
			walk(engine, typ.Schema.Key, entry.KeyOrdinal, visit, seen)
			walk(engine, typ.Schema.Value, entry.ValueOrdinal, visit, seen)
		}
	}
}

func walkObject(engine read.Engine, typ read.TypeState, ordinal int32, visit VisitFunc, seen map[string]struct{}) {
	for _, field := range typ.Schema.Fields {
		if field.Type != schema.Reference {
			continue
		}
		child, ok := typ.Object.ReadOrdinal(ordinal, field.Name)
		if ok {
			walk(engine, field.ReferencedType, child, visit, seen)
		}
	}
}
