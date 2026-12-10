// SPDX-License-Identifier: Apache-2.0

package codegen

import (
	"go/token"
	"sort"
	"strings"
	"unicode"

	"github.com/shadow-technologies/hollow-native/go/internal/keypath"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// Names lists the identifiers Generate gives a data model's API: what each
// schema type and field is called in Go. It is how a tool that writes code
// against a generated API (or a reader of one) maps the data model to it.
//
// Identifiers are derived from schema names (see the section Names of the
// package documentation for the rules); when two of them collide, the one claimed later gets a trailing underscore,
// repeated until it is unique. Claims are made in this order: the API's own
// identifiers, then every type's handle, then the types' derived
// identifiers, each in type-name order; within a handle, its fixed methods,
// then field getters in schema order, then the extra accessors.
type Names struct {
	// API is the API type, Java's generated <APIName> class.
	API string
	// NewAPI creates the API over a read state; BindAPI binds it to a
	// consumer.
	NewAPI, BindAPI string
	// Types are in type-name order.
	Types []TypeNames
}

// TypeNames are the identifiers of one schema type.
type TypeNames struct {
	// Schema is the type's schema.
	Schema schema.Schema
	// Handle is the record handle type: Java's generated class for the type.
	Handle string
	// TypeAPI is the type API type: Java's <Type>TypeAPI.
	TypeAPI string
	// Get, All and TypeAPIMethod are the API methods returning a record by
	// ordinal, iterating every record, and returning the type API: Java's
	// get<Type>(ordinal), getAll<Type>() and get<Type>TypeAPI().
	Get, All, TypeAPIMethod string
	// Getters are the field getters of an object type, in schema order.
	Getters []string
	// PrimaryKeyIndex and NewPrimaryKeyIndex are the typed primary-key
	// index and its constructor (empty when the type has no primary key or
	// it cannot be resolved in the data model).
	PrimaryKeyIndex, NewPrimaryKeyIndex string
	// NewUniqueKeyIndex and NewHashIndex create untyped-key indexes over an
	// object type.
	NewUniqueKeyIndex, NewHashIndex string

	// equals[i] is the Is<Field>Equal method of string field i, and
	// shortcut[i] the <Getter>As<Kind> method of reference field i whose
	// target type has a single scalar field ("" when there is none).
	equals, shortcut []string
}

// namespace hands out unique identifiers.
type namespace map[string]bool

func (n namespace) claim(name string) string {
	for n[name] {
		name += "_"
	}
	n[name] = true
	return name
}

// exportName turns a schema name into an exported Go identifier: characters
// that cannot appear in one separate words, an upper-case letter after a
// lower-case letter or a digit starts a new word, and every word starts upper case
// ("movie_title" and "movieTitle" become "MovieTitle"). A word that is one
// of Go's common initialisms is written in capitals, as Go names do
// ("id" and "actorId" become "ID" and "ActorID", "url" "URL"). A name that
// would start with a digit is prefixed with "X"; a name with nothing usable
// becomes "Record".
func exportName(name string) string {
	var words [][]rune
	var word []rune
	flush := func() {
		if len(word) > 0 {
			words = append(words, word)
			word = nil
		}
	}
	var prev rune
	for _, r := range name {
		if !unicode.IsLetter(r) && !unicode.IsDigit(r) {
			flush()
			prev = 0
			continue
		}
		if unicode.IsUpper(r) && (unicode.IsLower(prev) || unicode.IsDigit(prev)) {
			flush()
		}
		word = append(word, r)
		prev = r
	}
	flush()
	var b strings.Builder
	for _, w := range words {
		if b.Len() == 0 && (unicode.IsDigit(w[0]) || !unicode.IsUpper(unicode.ToUpper(w[0]))) {
			b.WriteByte('X')
		}
		if upper := strings.ToUpper(string(w)); initialisms[upper] {
			b.WriteString(upper)
			continue
		}
		b.WriteRune(unicode.ToUpper(w[0]))
		b.WriteString(string(w[1:]))
	}
	if b.Len() == 0 {
		return "Record"
	}
	return b.String()
}

// initialisms are the common initialisms Go names write in capitals (the
// list of golint and staticcheck).
var initialisms = map[string]bool{}

func init() {
	for _, w := range strings.Fields(`ACL API ASCII CPU CSS DNS EOF GUID HTML HTTP HTTPS ID IP JSON LHS QPS RAM RHS
		RPC SLA SMTP SQL SSH TCP TLS TTL UDP UI UID UUID URI URL UTF8 VM XML XMPP XSRF XSS`) {
		initialisms[w] = true
	}
}

// paramName turns a key field path into a parameter name: lower camel case,
// with an underscore appended to a Go keyword or predeclared identifier.
func paramName(path string) string {
	rs := []rune(exportName(strings.TrimSuffix(path, "!")))
	// Lower-case the first letter or, when the name starts with an
	// initialism, all of it ("ID" gives "id", "URLPath" "urlPath").
	lower := 1
	for ini := range initialisms {
		r := []rune(ini)
		if len(r) > lower && strings.HasPrefix(string(rs), ini) && (len(rs) == len(r) || unicode.IsUpper(rs[len(r)])) {
			lower = len(r)
		}
	}
	for i := range lower {
		rs[i] = unicode.ToLower(rs[i])
	}
	n := string(rs)
	if token.IsKeyword(n) || predeclared[n] {
		n += "_"
	}
	return n
}

var predeclared = map[string]bool{}

func init() {
	for _, n := range strings.Fields(`any bool byte comparable complex64 complex128 error float32 float64
		int int8 int16 int32 int64 rune string uint uint8 uint16 uint32 uint64 uintptr
		true false iota nil append cap clear close complex copy delete imag len make max min new
		panic print println real recover`) {
		predeclared[n] = true
	}
}

// Fixed method names of the generated types, claimed before any name
// derived from the data model.
var (
	apiMethods    = []string{"Engine"}
	handleMethods = []string{"Ordinal", "API", "TypeAPI"}
)

// assignNames computes the identifiers of the API for schemas.
func assignNames(schemas []schema.Schema, cfg Config) Names {
	sorted := append([]schema.Schema(nil), schemas...)
	sort.Slice(sorted, func(i, j int) bool { return sorted[i].Name < sorted[j].Name })
	pkg := namespace{}
	n := Names{API: pkg.claim(cfg.APIName)}
	n.NewAPI = pkg.claim("New" + n.API)
	n.BindAPI = pkg.claim("Bind" + n.API)
	n.Types = make([]TypeNames, len(sorted))
	for i, s := range sorted {
		n.Types[i] = TypeNames{Schema: s, Handle: pkg.claim(exportName(s.Name))}
	}
	methods := namespace{}
	for _, m := range apiMethods {
		methods.claim(m)
	}
	for i := range n.Types {
		t := &n.Types[i]
		t.TypeAPI = pkg.claim(t.Handle + "TypeAPI")
		t.Get = methods.claim(t.Handle)
		t.All = methods.claim("All" + t.Handle)
		t.TypeAPIMethod = methods.claim(t.Handle + "TypeAPI")
	}
	byName := map[string]schema.Schema{}
	for _, s := range schemas {
		byName[s.Name] = s
	}
	for i := range n.Types {
		t := &n.Types[i]
		if t.Schema.Kind != schema.ObjectKind {
			continue
		}
		assignFieldNames(t, byName, cfg)
		if primaryKeyResolves(t.Schema, byName) {
			t.PrimaryKeyIndex = pkg.claim(t.Handle + "PrimaryKeyIndex")
			t.NewPrimaryKeyIndex = pkg.claim("New" + t.Handle + "PrimaryKeyIndex")
		}
		t.NewUniqueKeyIndex = pkg.claim("New" + t.Handle + "UniqueKeyIndex")
		t.NewHashIndex = pkg.claim("New" + t.Handle + "HashIndex")
	}
	return n
}

// primaryKeyResolves reports whether every primary key field path of s
// resolves in the data model, which a typed primary-key index needs.
func primaryKeyResolves(s schema.Schema, byName map[string]schema.Schema) bool {
	if len(s.PrimaryKey) == 0 {
		return false
	}
	lookup := func(name string) (schema.Schema, bool) {
		s, ok := byName[name]
		return s, ok
	}
	for _, path := range s.PrimaryKey {
		if _, _, err := keypath.Resolve(lookup, s.Name, path); err != nil {
			return false
		}
	}
	return true
}

// assignFieldNames names the accessors of an object type's handle.
func assignFieldNames(t *TypeNames, byName map[string]schema.Schema, cfg Config) {
	methods := namespace{}
	for _, m := range handleMethods {
		methods.claim(m)
	}
	fields := t.Schema.Fields
	t.Getters = make([]string, len(fields))
	t.equals = make([]string, len(fields))
	t.shortcut = make([]string, len(fields))
	for i, f := range fields {
		t.Getters[i] = methods.claim(getterName(f, cfg))
	}
	for i, f := range fields {
		switch {
		case f.Type == schema.String:
			t.equals[i] = methods.claim("Is" + exportName(f.Name) + "Equal")
		case f.Type == schema.Reference:
			if kind, ok := shortcutKind(byName, f.ReferencedType); ok {
				t.shortcut[i] = methods.claim(t.Getters[i] + "As" + kindSuffix[kind])
			}
		}
	}
}

// getterName is the accessor name of a field before collisions are
// resolved: the field name exported, after the configured getter prefix,
// or with an "Is" prefix for booleans when that option is set.
func getterName(f schema.Field, cfg Config) string {
	name := exportName(f.Name)
	switch {
	case cfg.GetterPrefix != "":
		return cfg.GetterPrefix + name
	case cfg.BooleanIsPrefix && f.Type == schema.Boolean:
		if r := []rune(name); len(r) > 2 && strings.HasPrefix(name, "Is") && unicode.IsUpper(r[2]) {
			return name
		}
		return "Is" + name
	}
	return name
}

// shortcutKind reports the field type of a type that has exactly one
// scalar (non-reference) field, such as Hollow's boxed String { string
// value; }.
func shortcutKind(byName map[string]schema.Schema, typeName string) (schema.FieldType, bool) {
	s, ok := byName[typeName]
	if !ok || s.Kind != schema.ObjectKind || len(s.Fields) != 1 || s.Fields[0].Type == schema.Reference {
		return "", false
	}
	return s.Fields[0].Type, true
}

var kindSuffix = map[schema.FieldType]string{
	schema.Int: "Int", schema.Long: "Long", schema.Boolean: "Bool", schema.Float: "Float",
	schema.Double: "Double", schema.String: "String", schema.Bytes: "Bytes",
}
