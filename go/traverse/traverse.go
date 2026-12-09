package traverse

import (
	"fmt"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

type VisitFunc func(typeName string, ordinal int32) bool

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
