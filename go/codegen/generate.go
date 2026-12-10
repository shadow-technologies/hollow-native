// SPDX-License-Identifier: Apache-2.0

package codegen

import (
	"bytes"
	"fmt"
	"go/format"
	"regexp"
	"sort"
	"strconv"
	"strings"

	"github.com/shadow-technologies/hollow-native/go/internal/keypath"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// Config configures Generate.
type Config struct {
	// Package is the generated file's package name.
	Package string
	// APIName names the API type (Java's API class name); default
	// "HollowAPI".
	APIName string
	// GetterPrefix, if set, starts every field getter (for example "Get"
	// gives GetTitle, as Java's getTitle).
	GetterPrefix string
	// BooleanIsPrefix names boolean getters Is<Field> when no GetterPrefix
	// is set (Java's useBooleanFieldErgonomics).
	BooleanIsPrefix bool
	// License, if set, is an SPDX license expression (for example
	// "Apache-2.0") written as the generated file's first line,
	// "// SPDX-License-Identifier: <License>". Nothing is written when it is
	// empty: the generated code belongs to whoever generates it, and the
	// generator does not choose its license.
	License string
}

// spdxExpression matches the characters an SPDX license expression is made
// of, so that License cannot inject code into the generated file.
var spdxExpression = regexp.MustCompile(`^[A-Za-z0-9.+:() -]+$`)

func (c Config) withDefaults() Config {
	if strings.TrimSpace(c.APIName) == "" {
		c.APIName = "HollowAPI"
	}
	c.APIName = exportName(c.APIName)
	if strings.TrimSpace(c.GetterPrefix) != "" {
		c.GetterPrefix = exportName(c.GetterPrefix)
	} else {
		c.GetterPrefix = ""
	}
	return c
}

// NamesOf returns the identifiers Generate gives the API of schemas. It
// returns an error when a schema is not valid or when two schemas declare
// the same type.
func NamesOf(schemas []schema.Schema, cfg Config) (Names, error) {
	if err := checkSchemas(schemas); err != nil {
		return Names{}, err
	}
	return assignNames(schemas, cfg.withDefaults()), nil
}

// Generate generates the typed API of a data model: Go source, gofmt-ed and
// deterministic. See the package documentation for what it contains. It
// returns an error when cfg has no package name, when a schema is not valid,
// when a name in a schema holds a non-printable character (see the package
// documentation, Names), or when two schemas declare the same type.
func Generate(schemas []schema.Schema, cfg Config) ([]byte, error) {
	cfg = cfg.withDefaults()
	if cfg.Package == "" {
		return nil, fmt.Errorf("codegen: no package name")
	}
	if cfg.License != "" && !spdxExpression.MatchString(cfg.License) {
		return nil, fmt.Errorf("codegen: license %q is not an SPDX license expression", cfg.License)
	}
	if err := checkSchemas(schemas); err != nil {
		return nil, err
	}
	g := &generator{cfg: cfg, names: assignNames(schemas, cfg), byName: map[string]*typeInfo{}, schemas: map[string]schema.Schema{}}
	for _, s := range schemas {
		g.schemas[s.Name] = s
	}
	for i := range g.names.Types {
		t := &g.names.Types[i]
		g.byName[t.Schema.Name] = &typeInfo{field: fmt.Sprintf("t%d", i), index: i, names: t}
	}
	g.generate()
	src, err := format.Source(g.out.Bytes())
	if err != nil {
		return nil, fmt.Errorf("codegen: generated code does not parse (a generator bug): %w", err)
	}
	return src, nil
}

func checkSchemas(schemas []schema.Schema) error {
	seen := map[string]bool{}
	for _, s := range schemas {
		if err := s.Validate(); err != nil {
			return fmt.Errorf("codegen: %w", err)
		}
		if err := checkPrintable(s); err != nil {
			return fmt.Errorf("codegen: type %q: %w", s.Name, err)
		}
		if seen[s.Name] {
			return fmt.Errorf("codegen: type %s is declared twice", s.Name)
		}
		seen[s.Name] = true
	}
	return nil
}

// checkPrintable refuses a schema with a name, or a key field path, that
// holds a character strconv.IsPrint rejects (a line break, say). Names are
// written into the generated file's comments, and Hollow allows any string
// as a name, so a name from an untrusted schema (one read from a blob) must
// not be able to end a comment and inject code.
func checkPrintable(s schema.Schema) error {
	names := []string{s.Name, s.Element, s.Key, s.Value}
	names = append(names, s.PrimaryKey...)
	names = append(names, s.HashKey...)
	for _, f := range s.Fields {
		names = append(names, f.Name, f.ReferencedType)
	}
	for _, name := range names {
		for _, r := range name {
			if !strconv.IsPrint(r) {
				return fmt.Errorf("name %q holds the non-printable character %U", name, r)
			}
		}
	}
	return nil
}

type typeInfo struct {
	field string // the API struct's field holding the type API
	index int
	names *TypeNames
}

type generator struct {
	cfg     Config
	names   Names
	byName  map[string]*typeInfo
	schemas map[string]schema.Schema
	out     bytes.Buffer
	body    bytes.Buffer
	uses    map[string]bool
}

func (g *generator) p(format string, args ...any) {
	fmt.Fprintf(&g.body, format, args...)
	g.body.WriteByte('\n')
}

// handle returns the Go type of a reference to typeName: its handle, or
// int32 (an ordinal) when the data model does not declare the type.
func (g *generator) handle(typeName string) string {
	if t := g.byName[typeName]; t != nil {
		return t.names.Handle
	}
	return "int32"
}

// handleExpr builds a reference to typeName at ordinal from a handle whose
// type API is typeAPIExpr, through that type API's link to typeName.
func (g *generator) handleExpr(typeName, typeAPIExpr, ordinal string) string {
	if t := g.byName[typeName]; t != nil {
		return fmt.Sprintf("%s{%s.l%ds, %s.l%d, %s}", t.names.Handle, typeAPIExpr, t.index, typeAPIExpr, t.index, ordinal)
	}
	return ordinal
}

// links returns the known types a type's handles refer to, in index order.
func (g *generator) links(s schema.Schema) []*typeInfo {
	var names []string
	switch s.Kind {
	case schema.ObjectKind:
		for _, f := range s.Fields {
			if f.Type == schema.Reference {
				names = append(names, f.ReferencedType)
			}
		}
	case schema.ListKind, schema.SetKind:
		names = []string{s.Element}
	case schema.MapKind:
		names = []string{s.Key, s.Value}
	}
	seen := map[int]bool{}
	var out []*typeInfo
	for _, n := range names {
		if t := g.byName[n]; t != nil && !seen[t.index] {
			seen[t.index] = true
			out = append(out, t)
		}
	}
	sort.Slice(out, func(i, j int) bool { return out[i].index < out[j].index })
	return out
}

func stateTypeOf(k schema.Kind) string {
	switch k {
	case schema.ObjectKind:
		return "ObjectState"
	case schema.ListKind:
		return "ListState"
	case schema.SetKind:
		return "SetState"
	default:
		return "MapState"
	}
}

func (g *generator) zero(typeName string) string {
	if t := g.byName[typeName]; t != nil {
		return t.names.Handle + "{}"
	}
	return "-1"
}

// ordinalOf is the ordinal of a reference value expr of typeName.
func (g *generator) ordinalOf(typeName, expr string) string {
	if g.byName[typeName] != nil {
		return expr + ".ordinal"
	}
	return expr
}

func (g *generator) generate() {
	g.uses = map[string]bool{"api": true, "consumer": true, "read": true}
	g.api()
	for i := range g.names.Types {
		t := &g.names.Types[i]
		switch t.Schema.Kind {
		case schema.ObjectKind:
			g.object(t)
		case schema.ListKind:
			g.list(t)
		case schema.SetKind:
			g.set(t)
		case schema.MapKind:
			g.mapType(t)
		}
	}
	for i := range g.names.Types {
		if t := &g.names.Types[i]; t.Schema.Kind == schema.ObjectKind {
			g.indexes(t)
		}
	}

	if g.cfg.License != "" {
		fmt.Fprintf(&g.out, "// SPDX-License-Identifier: %s\n\n", g.cfg.License)
	}
	fmt.Fprintf(&g.out, "// Code generated by hollow-codegen. DO NOT EDIT.\n\n")
	fmt.Fprintf(&g.out, "package %s\n\nimport (\n", g.cfg.Package)
	if g.uses["iter"] {
		g.out.WriteString("\t\"iter\"\n\n")
	}
	for _, imp := range []struct{ name, path string }{
		{"api", "github.com/shadow-technologies/hollow-native/go/api"},
		{"consumer", "github.com/shadow-technologies/hollow-native/go/consumer"},
		{"read", "github.com/shadow-technologies/hollow-native/go/read"},
		{"schema", "github.com/shadow-technologies/hollow-native/go/schema"},
	} {
		if g.uses[imp.name] {
			fmt.Fprintf(&g.out, "\t%q\n", imp.path)
		}
	}
	g.out.WriteString(")\n\n")
	g.out.Write(g.body.Bytes())
}

func (g *generator) api() {
	n := g.names
	g.p("// %s reads one version of a Hollow data set through typed record handles:", n.API)
	g.p("// Java's generated %s (a HollowAPI). It covers these types:", n.API)
	g.p("//")
	for _, t := range n.Types {
		for _, line := range strings.Split(strings.TrimSpace(t.Schema.String()), "\n") {
			g.p("//\t%s", strings.TrimRight(line, " \t"))
		}
	}
	g.p("//")
	g.p("// Create one over a read state with %s, or follow a consumer with", n.NewAPI)
	g.p("// %s. An API value never changes: it reads the version it was created", n.BindAPI)
	g.p("// for, however the consumer moves on, and so do the records read through it.")
	g.p("// Every type state and field position is resolved when it is created.")
	g.p("type %s struct {", n.API)
	g.p("engine read.Engine")
	for _, t := range n.Types {
		g.p("%s %s", g.byName[t.Schema.Name].field, t.TypeAPI)
	}
	g.p("}\n")

	g.p("// %s returns the API of a read state.", n.NewAPI)
	g.p("func %s(engine read.Engine) *%s { return hollowBuild(engine, nil) }\n", n.NewAPI, n.API)

	g.p("// %s binds a %s to a consumer, which it then follows: Java's", n.BindAPI, n.API)
	g.p("// HollowConsumer built withGeneratedAPIClass(%s.class), whose getAPI() is", n.API)
	g.p("// the binding's Current(). Typed indexes are created over the binding.")
	g.p("func %s(c *consumer.Consumer) *api.Binding[*%s] { return api.Bind(c, hollowBuild) }\n", n.BindAPI, n.API)

	g.p("// hollowBuild creates the API of engine, reusing the resolved fields of")
	g.p("// types whose state did not change since previous.")
	g.p("func hollowBuild(engine read.Engine, previous *%s) *%s {", n.API, n.API)
	g.p("if previous == nil {")
	g.p("previous = &%s{}", n.API)
	g.p("}")
	g.p("a := &%s{engine: engine}", n.API)
	if len(n.Types) > 0 {
		g.p("b := api.NewBinder(engine)")
	} else {
		g.p("_ = previous")
	}
	for _, t := range n.Types {
		f := g.byName[t.Schema.Name].field
		g.p("a.%s.bind(a, b, &previous.%s)", f, f)
	}
	for _, t := range n.Types {
		if len(g.links(t.Schema)) > 0 {
			g.p("a.%s.link(a)", g.byName[t.Schema.Name].field)
		}
	}
	g.p("return a")
	g.p("}\n")

	g.p("// Engine returns the read state the API reads.")
	g.p("func (a *%s) Engine() read.Engine { return a.engine }\n", n.API)
	for _, t := range n.Types {
		f := g.byName[t.Schema.Name].field
		g.p("// %s returns the %s record at ordinal: Java's get%s(ordinal).", t.Get, t.Schema.Name, t.Handle)
		g.p("func (a *%s) %s(ordinal int32) %s { return %s{a.%s.state, &a.%s, ordinal} }\n", n.API, t.Get, t.Handle, t.Handle, f, f)
		g.p("// %s iterates every %s record in ascending ordinal order: Java's getAll%s().", t.All, t.Schema.Name, t.Handle)
		g.p("func (a *%s) %s() iter.Seq[%s] { return a.%s.All() }\n", n.API, t.All, t.Handle, f)
		g.p("// %s returns the %s type API: Java's get%sTypeAPI().", t.TypeAPIMethod, t.Schema.Name, t.Handle)
		g.p("func (a *%s) %s() *%s { return &a.%s }\n", n.API, t.TypeAPIMethod, t.TypeAPI, f)
		g.uses["iter"] = true
	}
}

// typeAPI writes what every kind of type API has.
func (g *generator) typeAPI(t *TypeNames, stateType string, extraFields ...string) {
	n := g.names
	g.p("// %s is the %s type of one %s version: Java's %sTypeAPI.", t.TypeAPI, t.Schema.Name, n.API, t.Handle)
	g.p("type %s struct {", t.TypeAPI)
	g.p("api *%s", n.API)
	g.p("state *read.%s", stateType)
	for _, f := range extraFields {
		g.p("%s", f)
	}
	links := g.links(t.Schema)
	if len(links) > 0 {
		g.p("// links to the types the records refer to, resolved once per version")
	}
	for _, l := range links {
		g.p("l%d *%s", l.index, l.names.TypeAPI)
		g.p("l%ds *read.%s", l.index, stateTypeOf(l.names.Schema.Kind))
	}
	g.p("}\n")
	if len(links) > 0 {
		g.p("func (t *%s) link(a *%s) {", t.TypeAPI, n.API)
		for _, l := range links {
			g.p("t.l%d, t.l%ds = &a.%s, a.%s.state", l.index, l.index, l.field, l.field)
		}
		g.p("}\n")
	}
	g.p("// API returns the API version the type belongs to.")
	g.p("func (t *%s) API() *%s { return t.api }\n", t.TypeAPI, n.API)
	g.p("// State returns the type's read state (Java's getTypeDataAccess()): an empty")
	g.p("// state when the data has no %s type.", t.Schema.Name)
	g.p("func (t *%s) State() *read.%s { return t.state }\n", t.TypeAPI, stateType)
	g.p("// Get returns the record at ordinal. It does not check that the ordinal")
	g.p("// holds a record; an unpopulated ordinal reads as empty, its fields as null.")
	g.p("func (t *%s) Get(ordinal int32) %s { return %s{t.state, t, ordinal} }\n", t.TypeAPI, t.Handle, t.Handle)
	g.p("// All iterates the records in ascending ordinal order.")
	g.p("func (t *%s) All() iter.Seq[%s] {", t.TypeAPI, t.Handle)
	g.p("return func(yield func(%s) bool) {", t.Handle)
	g.p("for o := range read.PopulatedOrdinals(t.state.Populated) {")
	g.p("if !yield(%s{t.state, t, o}) {", t.Handle)
	g.p("return")
	g.p("}")
	g.p("}")
	g.p("}")
	g.p("}\n")
	g.p("// Count returns the number of records.")
	g.p("func (t *%s) Count() int { return t.state.PopulatedCount() }\n", t.TypeAPI)
	g.p("// MaxOrdinal returns the highest ordinal the state has room for (-1 if none).")
	g.p("func (t *%s) MaxOrdinal() int32 { return t.state.MaxOrdinal }\n", t.TypeAPI)
	g.p("// IsPopulated reports whether ordinal holds a record.")
	g.p("func (t *%s) IsPopulated(ordinal int32) bool { return t.state.IsPopulated(ordinal) }\n", t.TypeAPI)
}

// handleType writes a record handle's type and fixed methods.
func (g *generator) handleType(t *TypeNames, recv, stateType, javaKind string) {
	n := g.names
	g.p("// %s is %s %s record: Java's generated %s (a %s).", t.Handle, article(t.Schema.Name), t.Schema.Name, t.Handle, javaKind)
	g.p("// It is three words (the type's state and API, and an ordinal) and stays")
	g.p("// valid for as long as its %s is; copy it freely. The zero %s is no", n.API, t.Handle)
	g.p("// record (Java's null), and its methods panic.")
	g.p("type %s struct {", t.Handle)
	g.p("s *read.%s // t.state, kept here to save a load per field", stateType)
	g.p("t *%s", t.TypeAPI)
	g.p("ordinal int32")
	g.p("}\n")
	g.p("// Ordinal returns the record's ordinal.")
	g.p("func (%s %s) Ordinal() int32 { return %s.ordinal }\n", recv, t.Handle, recv)
	g.p("// API returns the API version the record was read through.")
	g.p("func (%s %s) API() *%s { return %s.t.api }\n", recv, t.Handle, n.API, recv)
	g.p("// TypeAPI returns the record's type API.")
	g.p("func (%s %s) TypeAPI() *%s { return %s.t }\n", recv, t.Handle, t.TypeAPI, recv)
}

var scalarGo = map[schema.FieldType]struct{ goType, read, zero string }{
	schema.Int:     {"int32", "ReadIntByIndex", "0"},
	schema.Long:    {"int64", "ReadLongByIndex", "0"},
	schema.Boolean: {"bool", "ReadBoolByIndex", "false"},
	schema.Float:   {"float32", "ReadFloatByIndex", "0"},
	schema.Double:  {"float64", "ReadDoubleByIndex", "0"},
	schema.String:  {"string", "ReadStringByIndex", `""`},
	schema.Bytes:   {"[]byte", "ReadBytesByIndex", "nil"},
}

func (g *generator) object(t *TypeNames) {
	info := g.byName[t.Schema.Name]
	fields := t.Schema.Fields
	g.typeAPI(t, "ObjectState", fmt.Sprintf("f [%d]int // the state's position of each field, -1 if absent", len(fields)))
	g.p("var hollowFields%d = [%d]api.Field{", info.index, len(fields))
	for _, f := range fields {
		g.p("{Name: %q, Type: schema.%s},", f.Name, fieldTypeConst(f.Type))
		g.uses["schema"] = true
	}
	g.p("}\n")
	g.p("func (t *%s) bind(a *%s, b api.Binder, prev *%s) {", t.TypeAPI, g.names.API, t.TypeAPI)
	g.p("t.api = a")
	g.p("t.state = b.Object(%q)", t.Schema.Name)
	g.p("if t.state == prev.state {")
	g.p("t.f = prev.f")
	g.p("return")
	g.p("}")
	g.p("api.BindFields(t.state, hollowFields%d[:], t.f[:])", info.index)
	g.p("}\n")

	g.handleType(t, "r", "ObjectState", "HollowObject")
	for i, f := range fields {
		getter := t.Getters[i]
		if f.Type != schema.Reference {
			sg := scalarGo[f.Type]
			g.p("// %s returns the %s field (%s); ok is false when it is null, where Java's", getter, f.Name, f.Type)
			g.p("// boxed getter returns null.")
			g.p("func (r %s) %s() (%s, bool) { return r.s.%s(r.ordinal, r.t.f[%d]) }\n", t.Handle, getter, sg.goType, sg.read, i)
			if eq := t.equals[i]; eq != "" {
				g.p("// %s reports whether the %s field is value (Java's is%sEqual).", eq, f.Name, exportName(f.Name))
				g.p("func (r %s) %s(value string) bool {", t.Handle, eq)
				g.p("v, ok := r.s.ReadStringByIndex(r.ordinal, r.t.f[%d])", i)
				g.p("return ok && v == value")
				g.p("}\n")
			}
			continue
		}
		target := g.byName[f.ReferencedType]
		if target == nil {
			g.p("// %s returns the ordinal of the %s record the %s field refers to; ok is", getter, f.ReferencedType, f.Name)
			g.p("// false when it is null. (%s is not part of the generated data model.)", f.ReferencedType)
			g.p("func (r %s) %s() (int32, bool) { return r.s.ReadOrdinalByIndex(r.ordinal, r.t.f[%d]) }\n", t.Handle, getter, i)
			continue
		}
		g.p("// %s returns the %s record the %s field refers to; ok is false when it", getter, f.ReferencedType, f.Name)
		g.p("// is null (Java's get%s() returning null).", exportName(f.Name))
		g.p("func (r %s) %s() (%s, bool) {", t.Handle, getter, target.names.Handle)
		g.p("o, ok := r.s.ReadOrdinalByIndex(r.ordinal, r.t.f[%d])", i)
		g.p("if !ok {")
		g.p("return %s{}, false", target.names.Handle)
		g.p("}")
		g.p("return %s, true", g.handleExpr(f.ReferencedType, "r.t", "o"))
		g.p("}\n")
		if sc := t.shortcut[i]; sc != "" {
			kind := target.names.Schema.Fields[0].Type
			sg := scalarGo[kind]
			g.p("// %s returns the %s field of the %s record the %s field refers", sc, target.names.Schema.Fields[0].Name, f.ReferencedType, f.Name)
			g.p("// to (Java's ergonomic shortcut); ok is false when either is null.")
			g.p("func (r %s) %s() (%s, bool) {", t.Handle, sc, sg.goType)
			g.p("o, ok := r.s.ReadOrdinalByIndex(r.ordinal, r.t.f[%d])", i)
			g.p("if !ok {")
			g.p("return %s, false", sg.zero)
			g.p("}")
			g.p("return r.t.l%ds.%s(o, r.t.l%d.f[0])", target.index, sg.read, target.index)
			g.p("}\n")
		}
	}
}

func fieldTypeConst(t schema.FieldType) string {
	switch t {
	case schema.Int:
		return "Int"
	case schema.Long:
		return "Long"
	case schema.Boolean:
		return "Boolean"
	case schema.Float:
		return "Float"
	case schema.Double:
		return "Double"
	case schema.String:
		return "String"
	case schema.Bytes:
		return "Bytes"
	default:
		return "Reference"
	}
}

func (g *generator) list(t *TypeNames) {
	elem := t.Schema.Element
	eh := g.handle(elem)
	g.typeAPI(t, "ListState")
	g.p("func (t *%s) bind(a *%s, b api.Binder, _ *%s) {", t.TypeAPI, g.names.API, t.TypeAPI)
	g.p("t.api = a")
	g.p("t.state = b.List(%q)", t.Schema.Name)
	g.p("}\n")
	g.handleType(t, "l", "ListState", "HollowList<"+eh+">")
	g.p("// Len returns the number of elements (Java's size()).")
	g.p("func (l %s) Len() int { return l.s.Size(l.ordinal) }\n", t.Handle)
	g.p("// Get returns element i (Java's get(i)). It panics if i is out of range.")
	g.p("func (l %s) Get(i int) %s {", t.Handle, eh)
	g.p("o, ok := l.s.ElementAt(l.ordinal, i)")
	g.p("if !ok {")
	g.p("panic(api.IndexOutOfRange(i, l.Len()))")
	g.p("}")
	g.p("return %s", g.handleExpr(elem, "l.t", "o"))
	g.p("}\n")
	g.p("// All iterates the elements and their indexes, in order.")
	g.p("func (l %s) All() iter.Seq2[int, %s] {", t.Handle, eh)
	g.p("return func(yield func(int, %s) bool) {", eh)
	g.p("i := 0")
	g.p("for o := range l.s.Values(l.ordinal) {")
	g.p("if !yield(i, %s) {", g.handleExpr(elem, "l.t", "o"))
	g.p("return")
	g.p("}")
	g.p("i++")
	g.p("}")
	g.p("}")
	g.p("}\n")
	g.p("// Values iterates the elements in order.")
	g.p("func (l %s) Values() iter.Seq[%s] {", t.Handle, eh)
	g.p("return func(yield func(%s) bool) {", eh)
	g.p("for o := range l.s.Values(l.ordinal) {")
	g.p("if !yield(%s) {", g.handleExpr(elem, "l.t", "o"))
	g.p("return")
	g.p("}")
	g.p("}")
	g.p("}")
	g.p("}\n")
}

// keyField is one resolved field of a hash key, as a Find parameter.
type keyField struct {
	param  string
	goType string
	hash   string // read.KeyHash method call adding the parameter
	match  string // read.HashKey method matching it
	arg    string // the value passed to the match method
	typ    schema.FieldType
}

// hashKeyParams resolves the hash key of a set or map against the data
// model. ok is false when the type declares none or it cannot be resolved,
// in which case no Find methods are generated.
func (g *generator) hashKeyParams(elementType string, hashKey []string, reserved ...string) ([]keyField, []schema.FieldType, bool) {
	if len(hashKey) == 0 {
		return nil, nil, false
	}
	lookup := func(name string) (schema.Schema, bool) {
		s, ok := g.schemas[name]
		return s, ok
	}
	used := namespace{}
	for _, r := range reserved {
		used.claim(r)
	}
	var fields []keyField
	var types []schema.FieldType
	for _, path := range hashKey {
		steps, typ, err := keypath.Resolve(lookup, elementType, path)
		if err != nil {
			return nil, nil, false
		}
		kf := keyField{param: used.claim(paramName(path))}
		switch typ {
		case schema.Reference:
			last := steps[len(steps)-1]
			ref := g.schemas[last.Type].Fields[last.Field].ReferencedType
			kf.goType = g.handle(ref)
			kf.arg = g.ordinalOf(ref, kf.param)
			kf.hash = "Reference(" + kf.arg + ")"
			kf.match = "MatchReference"
		default:
			kf.goType = scalarGo[typ].goType
			kf.arg = kf.param
			kf.hash = matchSuffix[typ] + "(" + kf.param + ")"
			kf.match = "Match" + matchSuffix[typ]
		}
		fields = append(fields, kf)
		types = append(types, typ)
	}
	return fields, types, true
}

var matchSuffix = map[schema.FieldType]string{
	schema.Int: "Int", schema.Long: "Long", schema.Boolean: "Bool", schema.Float: "Float",
	schema.Double: "Double", schema.String: "String", schema.Bytes: "Bytes",
}

// hashKeyVars declares the types of a findable hash key, which bind checks
// the read state's hash key against, and returns the variable's name.
func (g *generator) hashKeyVars(index int, types []schema.FieldType) string {
	typeNames := make([]string, len(types))
	for i, t := range types {
		typeNames[i] = "schema." + fieldTypeConst(t)
	}
	g.uses["schema"] = true
	name := fmt.Sprintf("hollowKeyTypes%d", index)
	g.p("var %s = []schema.FieldType{%s}\n", name, strings.Join(typeNames, ", "))
	return name
}

// bindHashKey writes the statements of bind that keep the state's hash key
// when it has the types Find was generated for.
func (g *generator) bindHashKey(typesVar string) {
	g.p("t.key = t.state.HashKey()")
	g.p("if !t.key.HasFieldTypes(%s) {", typesVar)
	g.p("t.key = nil")
	g.p("}")
}

func (g *generator) keyDoc(hashKey []string) string {
	return "(" + strings.Join(hashKey, ", ") + ")"
}

func params(fields []keyField) string {
	parts := make([]string, len(fields))
	for i, f := range fields {
		parts[i] = f.param + " " + f.goType
	}
	return strings.Join(parts, ", ")
}

func args(fields []keyField) string {
	parts := make([]string, len(fields))
	for i, f := range fields {
		parts[i] = f.param
	}
	return strings.Join(parts, ", ")
}

func hashExpr(fields []keyField) string {
	h := "read.KeyHash(0)"
	for _, f := range fields {
		h += "." + f.hash
	}
	return h
}

func matchExpr(fields []keyField, ordinal string) string {
	parts := make([]string, len(fields))
	for i, f := range fields {
		parts[i] = fmt.Sprintf("k.%s(%d, %s, %s)", f.match, i, ordinal, f.arg)
	}
	return strings.Join(parts, " && ")
}

// findReserved are the receiver and local names a Find method uses.
var findReserved = []string{"s", "m", "k", "e", "o", "ok", "ko", "vo", "api", "read", "schema", "iter", "consumer"}

func (g *generator) set(t *TypeNames) {
	info := g.byName[t.Schema.Name]
	elem := t.Schema.Element
	eh := g.handle(elem)
	keyFields, keyTypes, findable := g.hashKeyParams(elem, t.Schema.HashKey, findReserved...)
	var extra []string
	if findable {
		extra = append(extra, "key   *read.HashKey // the state's hash key, if Find can use it")
	}
	g.typeAPI(t, "SetState", extra...)
	var typesVar string
	if findable {
		typesVar = g.hashKeyVars(info.index, keyTypes)
	}
	g.p("func (t *%s) bind(a *%s, b api.Binder, _ *%s) {", t.TypeAPI, g.names.API, t.TypeAPI)
	g.p("t.api = a")
	g.p("t.state = b.Set(%q)", t.Schema.Name)
	if findable {
		g.bindHashKey(typesVar)
	}
	g.p("}\n")
	g.handleType(t, "s", "SetState", "HollowSet<"+eh+">")
	g.p("// Len returns the number of elements (Java's size()).")
	g.p("func (s %s) Len() int { return s.s.Size(s.ordinal) }\n", t.Handle)
	g.p("// All iterates the elements in Hollow's bucket order.")
	g.p("func (s %s) All() iter.Seq[%s] {", t.Handle, eh)
	g.p("return func(yield func(%s) bool) {", eh)
	g.p("for o := range s.s.Values(s.ordinal) {")
	g.p("if !yield(%s) {", g.handleExpr(elem, "s.t", "o"))
	g.p("return")
	g.p("}")
	g.p("}")
	g.p("}")
	g.p("}\n")
	g.p("// Contains reports whether the set holds element (Java's contains).")
	g.p("func (s %s) Contains(element %s) bool {", t.Handle, eh)
	g.p("return s.s.Contains(s.ordinal, %s)", g.ordinalOf(elem, "element"))
	g.p("}\n")
	if !findable {
		return
	}
	g.p("// Find returns the element whose hash key %s equals the given values", g.keyDoc(t.Schema.HashKey))
	g.p("// (Java's findElement).")
	g.p("func (s %s) Find(%s) (%s, bool) {", t.Handle, params(keyFields), eh)
	g.p("k := s.t.key")
	g.p("if k == nil {")
	g.p("return %s, false", g.zero(elem))
	g.p("}")
	g.p("o, ok := s.s.FindElementFunc(s.ordinal, %s, func(e int32) bool {", hashExpr(keyFields))
	g.p("return %s", matchExpr(keyFields, "e"))
	g.p("})")
	g.p("if !ok {")
	g.p("return %s, false", g.zero(elem))
	g.p("}")
	g.p("return %s, true", g.handleExpr(elem, "s.t", "o"))
	g.p("}\n")
}

func (g *generator) mapType(t *TypeNames) {
	info := g.byName[t.Schema.Name]
	key, value := t.Schema.Key, t.Schema.Value
	kh, vh := g.handle(key), g.handle(value)
	keyFields, keyTypes, findable := g.hashKeyParams(key, t.Schema.HashKey, findReserved...)
	var extra []string
	if findable {
		extra = append(extra, "key   *read.HashKey // the state's hash key, if FindEntry can use it")
	}
	g.typeAPI(t, "MapState", extra...)
	var typesVar string
	if findable {
		typesVar = g.hashKeyVars(info.index, keyTypes)
	}
	g.p("func (t *%s) bind(a *%s, b api.Binder, _ *%s) {", t.TypeAPI, g.names.API, t.TypeAPI)
	g.p("t.api = a")
	g.p("t.state = b.Map(%q)", t.Schema.Name)
	if findable {
		g.bindHashKey(typesVar)
	}
	g.p("}\n")
	g.handleType(t, "m", "MapState", "HollowMap<"+kh+", "+vh+">")
	g.p("// Len returns the number of entries (Java's size()).")
	g.p("func (m %s) Len() int { return m.s.Size(m.ordinal) }\n", t.Handle)
	g.p("// All iterates the entries in Hollow's bucket order.")
	g.p("func (m %s) All() iter.Seq2[%s, %s] {", t.Handle, kh, vh)
	g.p("return func(yield func(%s, %s) bool) {", kh, vh)
	g.p("for ko, vo := range m.s.All(m.ordinal) {")
	g.p("if !yield(%s, %s) {", g.handleExpr(key, "m.t", "ko"), g.handleExpr(value, "m.t", "vo"))
	g.p("return")
	g.p("}")
	g.p("}")
	g.p("}")
	g.p("}\n")
	g.p("// Keys iterates the keys in Hollow's bucket order.")
	g.p("func (m %s) Keys() iter.Seq[%s] {", t.Handle, kh)
	g.p("return func(yield func(%s) bool) {", kh)
	g.p("for ko := range m.s.All(m.ordinal) {")
	g.p("if !yield(%s) {", g.handleExpr(key, "m.t", "ko"))
	g.p("return")
	g.p("}")
	g.p("}")
	g.p("}")
	g.p("}\n")
	g.p("// Values iterates the values in Hollow's bucket order.")
	g.p("func (m %s) Values() iter.Seq[%s] {", t.Handle, vh)
	g.p("return func(yield func(%s) bool) {", vh)
	g.p("for _, vo := range m.s.All(m.ordinal) {")
	g.p("if !yield(%s) {", g.handleExpr(value, "m.t", "vo"))
	g.p("return")
	g.p("}")
	g.p("}")
	g.p("}")
	g.p("}\n")
	g.p("// Get returns the value the map holds for key (Java's get).")
	g.p("func (m %s) Get(key %s) (%s, bool) {", t.Handle, kh, vh)
	g.p("vo, ok := m.s.Get(m.ordinal, %s)", g.ordinalOf(key, "key"))
	g.p("if !ok {")
	g.p("return %s, false", g.zero(value))
	g.p("}")
	g.p("return %s, true", g.handleExpr(value, "m.t", "vo"))
	g.p("}\n")
	if !findable {
		return
	}
	g.p("// FindEntry returns the entry whose key's hash key %s equals the given", g.keyDoc(t.Schema.HashKey))
	g.p("// values (Java's findEntry).")
	g.p("func (m %s) FindEntry(%s) (%s, %s, bool) {", t.Handle, params(keyFields), kh, vh)
	g.p("k := m.t.key")
	g.p("if k == nil {")
	g.p("return %s, %s, false", g.zero(key), g.zero(value))
	g.p("}")
	g.p("ko, vo, ok := m.s.FindEntryFunc(m.ordinal, %s, func(e int32) bool {", hashExpr(keyFields))
	g.p("return %s", matchExpr(keyFields, "e"))
	g.p("})")
	g.p("if !ok {")
	g.p("return %s, %s, false", g.zero(key), g.zero(value))
	g.p("}")
	g.p("return %s, %s, true", g.handleExpr(key, "m.t", "ko"), g.handleExpr(value, "m.t", "vo"))
	g.p("}\n")
	g.p("// FindKey returns the key whose hash key %s equals the given values", g.keyDoc(t.Schema.HashKey))
	g.p("// (Java's findKey).")
	g.p("func (m %s) FindKey(%s) (%s, bool) {", t.Handle, params(keyFields), kh)
	g.p("ko, _, ok := m.FindEntry(%s)", args(keyFields))
	g.p("return ko, ok")
	g.p("}\n")
	g.p("// FindValue returns the value of the key whose hash key %s equals the", g.keyDoc(t.Schema.HashKey))
	g.p("// given values (Java's findValue).")
	g.p("func (m %s) FindValue(%s) (%s, bool) {", t.Handle, params(keyFields), vh)
	g.p("_, vo, ok := m.FindEntry(%s)", args(keyFields))
	g.p("return vo, ok")
	g.p("}\n")
}

// indexes writes an object type's index constructors.
func (g *generator) indexes(t *TypeNames) {
	n := g.names
	binding := "*api.Binding[*" + n.API + "]"
	handleFn := fmt.Sprintf("(*%s).%s", n.API, t.Get)
	if t.PrimaryKeyIndex != "" {
		if fields, ok := g.primaryKeyParams(t.Schema); ok {
			g.p("// %s finds %s records by their primary key %s: Java's", t.PrimaryKeyIndex, t.Schema.Name, g.keyDoc(t.Schema.PrimaryKey))
			g.p("// %s.uniqueIndex (a UniqueKeyIndex), and the generated %sPrimaryKeyIndex.", t.Handle, t.Handle)
			g.p("type %s struct {", t.PrimaryKeyIndex)
			g.p("idx *api.UniqueKeyIndex[*%s, %s]", n.API, t.Handle)
			g.p("}\n")
			g.p("// %s indexes the %s records of b's API by primary key. The index", t.NewPrimaryKeyIndex, t.Schema.Name)
			g.p("// follows the binding's versions.")
			g.p("func %s(b %s) (*%s, error) {", t.NewPrimaryKeyIndex, binding, t.PrimaryKeyIndex)
			g.p("idx, err := api.NewPrimaryKeyIndex(b, %q, %s)", t.Schema.Name, handleFn)
			g.p("if err != nil {")
			g.p("return nil, err")
			g.p("}")
			g.p("return &%s{idx}, nil", t.PrimaryKeyIndex)
			g.p("}\n")
			g.p("// Find returns the record with the given key (Java's findMatch), from the")
			g.p("// API version the index found it in.")
			g.p("func (i *%s) Find(%s) (%s, bool) {", t.PrimaryKeyIndex, params(fields), t.Handle)
			g.p("return i.idx.%s", primaryKeyLookup(fields))
			g.p("}\n")
			g.p("// Close stops the index from following its binding.")
			g.p("func (i *%s) Close() { i.idx.Close() }\n", t.PrimaryKeyIndex)
		}
	}
	g.p("// %s indexes the %s records of b's API by the given field paths:", t.NewUniqueKeyIndex, t.Schema.Name)
	g.p("// Java's UniqueKeyIndex.from(consumer, %s.class).usingPath(...). Its Find", t.Handle)
	g.p("// takes the key's values in path order.")
	g.p("func %s(b %s, fields ...string) (*api.UniqueKeyIndex[*%s, %s], error) {", t.NewUniqueKeyIndex, binding, n.API, t.Handle)
	g.p("return api.NewUniqueKeyIndex(b, %q, %s, fields...)", t.Schema.Name, handleFn)
	g.p("}\n")
	g.p("// %s indexes the %s records of b's API by the given match paths:", t.NewHashIndex, t.Schema.Name)
	g.p("// Java's HashIndex.from(consumer, %s.class).usingPath(...). Its Find", t.Handle)
	g.p("// returns every record matching the values, in path order.")
	g.p("func %s(b %s, matchPaths ...string) (*api.HashIndex[*%s, %s], error) {", t.NewHashIndex, binding, n.API, t.Handle)
	g.p("return api.NewHashIndex(b, %q, %s, matchPaths...)", t.Schema.Name, handleFn)
	g.p("}\n")
}

// primaryKeyLookup is the call of api.UniqueKeyIndex a primary key's Find
// makes: a typed lookup for a key of one field, Find for a composite key
// (its values are not boxed on the heap, as Find does not retain them).
func primaryKeyLookup(fields []keyField) string {
	if len(fields) == 1 {
		f := fields[0]
		switch f.typ {
		case schema.Long:
			return "FindInt64(" + f.arg + ")"
		case schema.Int, schema.Reference:
			return "FindInt64(int64(" + f.arg + "))"
		case schema.String:
			return "FindString(" + f.arg + ")"
		case schema.Boolean:
			return "FindBool(" + f.arg + ")"
		case schema.Double:
			return "FindFloat64(" + f.arg + ")"
		case schema.Float:
			return "FindFloat64(float64(" + f.arg + "))"
		case schema.Bytes:
			return "FindBytes(" + f.arg + ")"
		}
	}
	parts := make([]string, len(fields))
	for j, f := range fields {
		parts[j] = f.arg
	}
	return "Find(" + strings.Join(parts, ", ") + ")"
}

// primaryKeyParams resolves a primary key's fields to Find parameters.
func (g *generator) primaryKeyParams(s schema.Schema) ([]keyField, bool) {
	lookup := func(name string) (schema.Schema, bool) {
		s, ok := g.schemas[name]
		return s, ok
	}
	used := namespace{}
	for _, r := range []string{"i", "api", "read", "schema", "iter", "consumer"} {
		used.claim(r)
	}
	var fields []keyField
	for _, path := range s.PrimaryKey {
		steps, typ, err := keypath.Resolve(lookup, s.Name, path)
		if err != nil {
			return nil, false
		}
		kf := keyField{param: used.claim(paramName(path)), typ: typ}
		if typ == schema.Reference {
			last := steps[len(steps)-1]
			ref := g.schemas[last.Type].Fields[last.Field].ReferencedType
			kf.goType = g.handle(ref)
			kf.arg = g.ordinalOf(ref, kf.param)
		} else {
			kf.goType = scalarGo[typ].goType
			kf.arg = kf.param
		}
		fields = append(fields, kf)
	}
	return fields, true
}

// article returns the indefinite article for a word: "an" before a vowel
// letter, "a" otherwise.
func article(word string) string {
	if word != "" && strings.ContainsRune("AEIOUaeiou", rune(word[0])) {
		return "an"
	}
	return "a"
}
