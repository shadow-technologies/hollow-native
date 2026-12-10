// SPDX-License-Identifier: Apache-2.0

package scenario

import (
	"fmt"
	"math/rand/v2"
	"strings"
)

// Kind is the kind of a Hollow type.
type Kind int

const (
	Object Kind = iota
	List
	Set
	Map
)

// Scalar field type names, as written in Hollow's schema DSL. Any other
// FieldDef.Type is the name of a referenced type.
const (
	Int     = "int"
	Long    = "long"
	Float   = "float"
	Double  = "double"
	Boolean = "boolean"
	String  = "string"
	Bytes   = "bytes"
)

// FieldDef is one field of an object type.
type FieldDef struct {
	Name string
	Type string
	// Required keeps the generator from making the field null.
	Required bool
	// Cardinality, for int fields, draws values from [0, Cardinality) so
	// that many records share a value.
	Cardinality int
}

// IsScalar reports whether the field holds a value rather than a reference.
func (f FieldDef) IsScalar() bool {
	switch f.Type {
	case Int, Long, Float, Double, Boolean, String, Bytes:
		return true
	}
	return false
}

// TypeDef is one type of a data model.
type TypeDef struct {
	Name       string
	Kind       Kind
	Fields     []FieldDef // Object
	PrimaryKey []string   // Object
	Element    string     // List, Set
	Key, Value string     // Map
	HashKey    []string   // Set, Map
}

// Model is a data model the generator can populate. It is defined here,
// independently of any implementation's schema package, so that the suite's
// inputs do not depend on the code under test.
type Model struct {
	Types []TypeDef
	// TopLevel names the types the generator creates records for. Each must
	// be an object type whose primary key is a single long field named "id".
	TopLevel  []string
	NumShards map[string]int
}

// Type returns the named type.
func (m Model) Type(name string) (TypeDef, bool) {
	for _, t := range m.Types {
		if t.Name == name {
			return t, true
		}
	}
	return TypeDef{}, false
}

// Renamed returns a copy of the model with types renamed. The curated models
// use Hollow's conventional boxed type names (String, Integer); renaming them
// gives the same shapes without names that collide with DSL keywords.
func (m Model) Renamed(names map[string]string) Model {
	rename := func(name string) string {
		if to, ok := names[name]; ok {
			return to
		}
		return name
	}
	out := Model{TopLevel: append([]string(nil), m.TopLevel...)}
	for _, t := range m.Types {
		t.Name = rename(t.Name)
		t.Element, t.Key, t.Value = rename(t.Element), rename(t.Key), rename(t.Value)
		fields := make([]FieldDef, len(t.Fields))
		for i, fd := range t.Fields {
			if !fd.IsScalar() {
				fd.Type = rename(fd.Type)
			}
			fields[i] = fd
		}
		t.Fields = fields
		out.Types = append(out.Types, t)
	}
	for i, name := range out.TopLevel {
		out.TopLevel[i] = rename(name)
	}
	if m.NumShards != nil {
		out.NumShards = map[string]int{}
		for name, n := range m.NumShards {
			out.NumShards[rename(name)] = n
		}
	}
	return out
}

// DSL renders the model in Hollow's schema DSL.
func (m Model) DSL() string {
	var b strings.Builder
	for _, t := range m.Types {
		switch t.Kind {
		case Object:
			b.WriteString(t.Name)
			if len(t.PrimaryKey) > 0 {
				fmt.Fprintf(&b, " @PrimaryKey(%s)", strings.Join(t.PrimaryKey, ", "))
			}
			b.WriteString(" {\n")
			for _, f := range t.Fields {
				fmt.Fprintf(&b, "    %s %s;\n", f.Type, f.Name)
			}
			b.WriteString("}\n")
		case List:
			fmt.Fprintf(&b, "%s List<%s>;\n", t.Name, t.Element)
		case Set:
			fmt.Fprintf(&b, "%s Set<%s>", t.Name, t.Element)
			if len(t.HashKey) > 0 {
				fmt.Fprintf(&b, " @HashKey(%s)", strings.Join(t.HashKey, ", "))
			}
			b.WriteString(";\n")
		case Map:
			fmt.Fprintf(&b, "%s Map<%s,%s>", t.Name, t.Key, t.Value)
			if len(t.HashKey) > 0 {
				fmt.Fprintf(&b, " @HashKey(%s)", strings.Join(t.HashKey, ", "))
			}
			b.WriteString(";\n")
		}
	}
	return b.String()
}

func obj(name string, pk []string, fields ...FieldDef) TypeDef {
	return TypeDef{Name: name, Kind: Object, PrimaryKey: pk, Fields: fields}
}

func f(typ, name string) FieldDef { return FieldDef{Name: name, Type: typ} }

var id = []string{"id"}

// boxed scalar holder types, as HollowObjectMapper would create them.
var (
	stringType  = obj("String", nil, f(String, "value"))
	integerType = obj("Integer", nil, f(Int, "value"))
)

// Models returns the curated data models, by name. Together they cover every
// field type, every collection kind, hash keys, nesting, and sharding.
func Models() map[string]Model {
	references := []TypeDef{
		obj("Movie", id, f(Long, "id"), f("String", "title"), f(Int, "year"), f("Studio", "studio"), f("Person", "director"), f(Boolean, "released")),
		obj("Studio", nil, f("String", "name"), f("Country", "country")),
		obj("Country", nil, f(String, "code")),
		obj("Person", nil, f("String", "name"), f(Int, "born")),
		stringType,
	}
	collections := []TypeDef{
		obj("Catalog", id, f(Long, "id"), f("ListOfString", "tags"), f("SetOfString", "genres"), f("SetOfInteger", "codes"),
			f("SetOfCast", "cast"), f("MapOfStringToString", "attrs"), f("MapOfCastToInteger", "billing"),
			f("MapOfIntegerToListOfString", "groups"), f("ListOfListOfString", "matrix")),
		obj("Cast", nil, f(Long, "actorId"), f("String", "role")),
		stringType,
		integerType,
		{Name: "ListOfString", Kind: List, Element: "String"},
		{Name: "ListOfListOfString", Kind: List, Element: "ListOfString"},
		{Name: "SetOfString", Kind: Set, Element: "String", HashKey: []string{"value"}},
		{Name: "SetOfInteger", Kind: Set, Element: "Integer"},
		{Name: "SetOfCast", Kind: Set, Element: "Cast", HashKey: []string{"actorId"}},
		{Name: "MapOfStringToString", Kind: Map, Key: "String", Value: "String", HashKey: []string{"value"}},
		{Name: "MapOfCastToInteger", Kind: Map, Key: "Cast", Value: "Integer", HashKey: []string{"actorId"}},
		{Name: "MapOfIntegerToListOfString", Kind: Map, Key: "Integer", Value: "ListOfString"},
	}
	wide := obj("Wide", id, f(Long, "id"))
	scalarTypes := []string{Int, Long, Float, Double, Boolean, String, Bytes}
	for i := 0; i < 42; i++ {
		wide.Fields = append(wide.Fields, f(scalarTypes[i%len(scalarTypes)], fmt.Sprintf("f%02d", i)))
	}
	sink := append([]TypeDef{
		obj("Primitive", id, f(Long, "id"), f(Int, "i"), f(Long, "l"), f(Float, "f"), f(Double, "d"), f(Boolean, "b"), f(String, "s"), f(Bytes, "y")),
	}, references[:4]...)
	sink = append(sink, collections...)

	return map[string]Model{
		"primitives": {
			Types: []TypeDef{
				obj("Primitive", id, f(Long, "id"), f(Int, "i"), f(Long, "l"), f(Float, "f"), f(Double, "d"), f(Boolean, "b"), f(String, "s"), f(Bytes, "y")),
			},
			TopLevel: []string{"Primitive"},
		},
		"references":  {Types: references, TopLevel: []string{"Movie"}},
		"collections": {Types: collections, TopLevel: []string{"Catalog"}},
		"wide":        {Types: []TypeDef{wide}, TopLevel: []string{"Wide"}},
		"sharded-objects": {
			Types: references, TopLevel: []string{"Movie"},
			NumShards: map[string]int{"Movie": 4, "String": 8, "Person": 2},
		},
		"sharded-collections": {
			Types: collections, TopLevel: []string{"Catalog"},
			NumShards: map[string]int{"Catalog": 2, "ListOfString": 4, "SetOfString": 2, "SetOfCast": 4, "MapOfStringToString": 2, "MapOfCastToInteger": 8, "String": 4},
		},
		"kitchen-sink": {Types: sink, TopLevel: []string{"Primitive", "Movie", "Catalog"}},
	}
}

// CatalogModel is the data model used by the performance comparison: a
// keyed top-level type with scalar fields of every width, shared references,
// and one collection of each kind, shaped like a typical Hollow dataset.
func CatalogModel() Model {
	req := func(fd FieldDef) FieldDef { fd.Required = true; return fd }
	year := req(f(Int, "year"))
	year.Cardinality = 120
	return Model{
		Types: []TypeDef{
			obj("Title", id, f(Long, "id"), req(f("String", "name")), year, req(f(Float, "rating")), req(f(Double, "score")),
				f(Boolean, "released"), f("Studio", "studio"), f("ListOfCredit", "credits"), f("SetOfString", "genres"),
				f("MapOfStringToString", "attributes"), f(Bytes, "artwork")),
			obj("Credit", nil, req(f("Person", "person")), f("String", "role"), f(Int, "billing")),
			obj("Person", nil, req(f("String", "name")), f(Int, "born")),
			obj("Studio", nil, req(f("String", "name")), f("String", "country")),
			stringType,
			{Name: "ListOfCredit", Kind: List, Element: "Credit"},
			{Name: "SetOfString", Kind: Set, Element: "String", HashKey: []string{"value"}},
			{Name: "MapOfStringToString", Kind: Map, Key: "String", Value: "String", HashKey: []string{"value"}},
		},
		TopLevel: []string{"Title"},
	}
}

// RandomModel builds a random acyclic data model from seed: a top-level
// keyed type over a pool of object and collection types of random shape.
func RandomModel(seed uint64) Model {
	r := rand.New(rand.NewPCG(seed, 0x9e3779b97f4a7c15))
	scalars := []string{Int, Long, Float, Double, Boolean, String, Bytes}
	// Types are created leaf-first; a type may only reference earlier ones,
	// which keeps the graph acyclic.
	types := []TypeDef{stringType}
	var refable []string // types usable as a reference/element target
	refable = append(refable, "String")
	// hashable maps a type to a scalar field usable as a hash key.
	hashable := map[string]string{"String": "value"}

	numObjects := 2 + r.IntN(4)
	for i := 0; i < numObjects; i++ {
		t := obj(fmt.Sprintf("Obj%d", i), nil)
		numFields := 1 + r.IntN(7)
		for j := 0; j < numFields; j++ {
			typ := scalars[r.IntN(len(scalars))]
			if r.IntN(3) == 0 {
				typ = refable[r.IntN(len(refable))]
			}
			t.Fields = append(t.Fields, f(typ, fmt.Sprintf("f%d", j)))
		}
		// Guarantee one key-capable scalar so the type can sit in keyed sets.
		t.Fields = append(t.Fields, f(Long, "key"))
		hashable[t.Name] = "key"
		types = append(types, t)
		refable = append(refable, t.Name)

		// Sometimes derive a collection over an existing type.
		if r.IntN(2) == 0 {
			target := refable[r.IntN(len(refable))]
			var c TypeDef
			switch r.IntN(3) {
			case 0:
				c = TypeDef{Name: fmt.Sprintf("List%d", i), Kind: List, Element: target}
			case 1:
				c = TypeDef{Name: fmt.Sprintf("Set%d", i), Kind: Set, Element: target}
				if key, ok := hashable[target]; ok && r.IntN(2) == 0 {
					c.HashKey = []string{key}
				}
			default:
				value := refable[r.IntN(len(refable))]
				c = TypeDef{Name: fmt.Sprintf("Map%d", i), Kind: Map, Key: target, Value: value}
				if key, ok := hashable[target]; ok && r.IntN(2) == 0 {
					c.HashKey = []string{key}
				}
			}
			types = append(types, c)
			refable = append(refable, c.Name)
		}
	}

	root := obj("Root", id, f(Long, "id"))
	numFields := 3 + r.IntN(6)
	for j := 0; j < numFields; j++ {
		typ := refable[r.IntN(len(refable))]
		if r.IntN(3) == 0 {
			typ = scalars[r.IntN(len(scalars))]
		}
		root.Fields = append(root.Fields, f(typ, fmt.Sprintf("f%d", j)))
	}
	types = append(types, root)

	m := Model{Types: types, TopLevel: []string{"Root"}}
	if r.IntN(2) == 0 {
		m.NumShards = map[string]int{}
		for _, t := range types {
			if r.IntN(3) == 0 {
				m.NumShards[t.Name] = 1 << (1 + r.IntN(3))
			}
		}
	}
	return m
}
