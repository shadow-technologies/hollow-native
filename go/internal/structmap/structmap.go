// SPDX-License-Identifier: Apache-2.0

// Package structmap holds the rules of the struct mapping, Go's counterpart
// of Java's HollowObjectMapper: how Go types map to Hollow schemas. The
// rules are written once, over an abstract model of Go types (Type), so that
// the producer (write.StructSchemas, AddStruct), which sees types through
// reflection, and hollow-codegen --go-source, which sees them in source
// code, derive the same schemas. write.StructSchemas documents the mapping.
package structmap

import (
	"errors"
	"fmt"
	"reflect"
	"slices"
	"strconv"
	"strings"

	"github.com/shadow-technologies/hollow-native/go/internal/keypath"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// Kind classifies a Go type for the mapping.
type Kind uint8

// The kinds of Go type the mapping distinguishes.
const (
	Unsupported Kind = iota // channels, functions, interfaces, arrays, complex numbers, ...
	Bool
	Int
	Int8
	Int16
	Int32
	Int64
	Uint
	Uint8
	Uint16
	Uint32
	Uint64
	Uintptr
	Float32
	Float64
	String
	Bytes // a slice of bytes
	Time  // time.Time
	Slice // any other slice
	Map
	Struct
	Pointer
)

var kindNames = [...]string{"unsupported", "bool", "int", "int8", "int16", "int32", "int64", "uint", "uint8", "uint16",
	"uint32", "uint64", "uintptr", "float32", "float64", "string", "[]byte", "time.Time", "slice", "map", "struct", "pointer"}

func (k Kind) String() string {
	if int(k) < len(kindNames) {
		return kindNames[k]
	}
	return "kind(" + strconv.Itoa(int(k)) + ")"
}

// IsScalar reports whether values of the kind fit in one object field:
// booleans, numbers and strings (not bytes, which are scalar but never
// referenced, nor time.Time).
func (k Kind) IsScalar() bool { return k >= Bool && k <= String && k != Uintptr }

// FieldType returns the Hollow field type a scalar kind (or Bytes) is
// stored as.
func (k Kind) FieldType() schema.FieldType {
	switch k {
	case Bool:
		return schema.Boolean
	case Int8, Int16, Int32, Uint8, Uint16:
		return schema.Int
	case Int, Int64, Uint, Uint32, Uint64:
		return schema.Long
	case Float32:
		return schema.Float
	case Float64:
		return schema.Double
	case String:
		return schema.String
	case Bytes:
		return schema.Bytes
	}
	return ""
}

// BoxedName returns the name of the one-field type a scalar of the kind is
// referenced as: Java's boxed type for the corresponding Java type
// (Integer for int32, Long for int64, Short for int16, Byte for int8,
// Character for uint16, ...).
func (k Kind) BoxedName() string {
	switch k {
	case Bool:
		return "Boolean"
	case Int8:
		return "Byte"
	case Int16:
		return "Short"
	case Int32, Uint8:
		return "Integer"
	case Uint16:
		return "Character"
	case Int, Int64, Uint, Uint32, Uint64:
		return "Long"
	case Float32:
		return "Float"
	case Float64:
		return "Double"
	case String:
		return "String"
	case Bytes:
		return "Bytes"
	case Time:
		return "Date"
	}
	return ""
}

// Type is the mapping's view of a Go type.
type Type interface {
	Kind() Kind
	// Name returns the name of a defined type, "" for an unnamed one.
	Name() string
	// String describes the type in messages, as package.Name.
	String() string
	// ID identifies the type: two Types with equal IDs are the same type.
	// IDs are comparable.
	ID() any
	// Elem returns the element type of a pointer, slice or map.
	Elem() Type
	// Key returns the key type of a map.
	Key() Type
	// NumField and Field describe a struct's fields, in declaration order.
	NumField() int
	Field(i int) Field
	// Method returns the result of calling the niladic method name the type
	// declares (with a value or pointer receiver): a string, a []string or
	// an int, or nil for a method without results. It reports false when
	// the type does not declare the method.
	Method(name string) (any, bool, error)
}

// Field is one field of a struct type.
type Field struct {
	Name     string
	Exported bool
	Embedded bool
	Tag      reflect.StructTag
	Type     Type
}

// The methods a type can declare to configure its mapping: Java's
// class-level annotations.
const (
	// MethodTypeName (func() string) names the type (@HollowTypeName).
	MethodTypeName = "HollowTypeName"
	// MethodPrimaryKey (func() []string) declares the primary key's field
	// paths (@HollowPrimaryKey).
	MethodPrimaryKey = "HollowPrimaryKey"
	// MethodNumShards (func() int) pins the type's shard count
	// (@HollowShardLargeType).
	MethodNumShards = "HollowNumShards"
	// MethodEnum (func()) marks a string type as an enum, which maps like a
	// Java enum: a reference to a type with a single field _name.
	MethodEnum = "HollowEnum"
)

// MappingKind is what a Mapping maps a Go type to.
type MappingKind uint8

// The kinds of mapping.
const (
	ObjectMapping MappingKind = iota // a struct: an object type with its fields
	BoxedMapping                     // a scalar or []byte: an object type with one field, value
	EnumMapping                      // an enum string type: an object type with one field, _name
	DateMapping                      // time.Time: an object type with one field, value, in milliseconds
	ListMapping
	SetMapping
	MapMapping
)

// Mapping maps a Go type to a Hollow type.
type Mapping struct {
	Kind   MappingKind
	Schema schema.Schema
	// GoType is the type mapped: a struct, a scalar, a slice or a map.
	GoType Type
	// Fields are the fields of an Object, in schema order.
	Fields []FieldMapping
	// Scalar is the Go kind of a Boxed, Enum or Date value.
	Scalar Kind
	// Elem is the element of a list or set and the key of a map; Value the
	// value of a map.
	Elem, Value *Mapping
	// Deps are the mappings this one references, in schema order.
	Deps []*Mapping
}

// FieldMapping maps one struct field to an object field.
type FieldMapping struct {
	// GoName names the Go field (for messages), Index locates it (a path
	// through embedded structs).
	GoName string
	Index  []int
	// Pointer reports a pointer field: nil is null.
	Pointer bool
	// Scalar is the Go kind of an inlined field (Target is nil).
	Scalar Kind
	// Target is the mapping a reference field references.
	Target *Mapping
}

// fieldOpts are the options of a field's `hollow` tag.
type fieldOpts struct {
	name                                   string
	key, inline, reference, set            bool
	typeName, elemType, keyType, valueType string
	hash                                   []string
	hashSet                                bool
	shards                                 int
}

// mappingOpts are the field options that select a mapping.
type mappingOpts struct {
	name, elemType, keyType, valueType string
	set, hashSet                       bool
	hash                               string // joined with "+"
}

type memoKey struct {
	id   any
	opts mappingOpts
}

// Builder derives mappings. One Builder checks the types it maps for name
// conflicts, so map every root type of one data model with the same one.
type Builder struct {
	memo    map[memoKey]*Mapping
	names   map[string]*Mapping
	shards  map[string]shardPin
	stack   []stackEntry
	pending []*Mapping // mappings whose keys are not validated yet
	roots   []*Mapping
}

type shardPin struct {
	n  int
	by string
}

type stackEntry struct {
	t     Type
	field string
}

// NewBuilder returns an empty Builder.
func NewBuilder() *Builder {
	return &Builder{memo: map[memoKey]*Mapping{}, names: map[string]*Mapping{}, shards: map[string]shardPin{}}
}

// Add maps a struct type (or a pointer to one) and every type it
// references, checking the result for name conflicts with what the Builder
// mapped before.
func (b *Builder) Add(t Type) (*Mapping, error) {
	if t.Kind() == Pointer {
		t = t.Elem()
	}
	if t.Kind() != Struct {
		return nil, fmt.Errorf("expected a struct, got %s", t)
	}
	b.stack = b.stack[:0]
	m, err := b.mapping(t, mappingOpts{})
	if err != nil {
		b.pending = nil
		return nil, err
	}
	if err := b.validateKeys(); err != nil {
		return nil, err
	}
	b.roots = append(b.roots, m)
	return m, nil
}

// Schemas returns the schemas of every type the Builder mapped, each type
// after the types it references and each name once.
func (b *Builder) Schemas() []schema.Schema {
	return Closure(b.roots...)
}

// NumShards returns the shard count pinned for a type name, or 0.
func (b *Builder) NumShards(name string) int { return b.shards[name].n }

// Closure returns the schemas of the mappings and of every mapping they
// reference, each after the ones it references and each name once.
func Closure(roots ...*Mapping) []schema.Schema {
	var out []schema.Schema
	seen := map[*Mapping]bool{}
	names := map[string]bool{}
	var visit func(*Mapping)
	visit = func(m *Mapping) {
		if seen[m] {
			return
		}
		seen[m] = true
		for _, d := range m.Deps {
			visit(d)
		}
		if !names[m.Schema.Name] {
			names[m.Schema.Name] = true
			out = append(out, m.Schema)
		}
	}
	for _, r := range roots {
		visit(r)
	}
	return out
}

func (b *Builder) mapping(t Type, mo mappingOpts) (*Mapping, error) {
	key := memoKey{t.ID(), mo}
	if m, ok := b.memo[key]; ok {
		return m, nil
	}
	for i, e := range b.stack {
		if e.t.ID() == t.ID() {
			path := make([]string, 0, len(b.stack)-i+1)
			for _, e := range b.stack[i:] {
				path = append(path, e.t.String()+"."+e.field)
			}
			path = append(path, t.String())
			return nil, fmt.Errorf("circular reference %s: Hollow does not support circular references", strings.Join(path, " -> "))
		}
	}
	var (
		m   *Mapping
		err error
	)
	switch t.Kind() {
	case Struct:
		m, err = b.object(t, mo.name)
	case Slice:
		m, err = b.collection(t, mo)
	case Map:
		m, err = b.mapOf(t, mo)
	case Time:
		m, err = b.oneField(t, DateMapping, Time, mo.name, "value", schema.Long)
	case Bytes:
		m, err = b.oneField(t, BoxedMapping, Bytes, mo.name, "value", schema.Bytes)
	default:
		switch {
		case isEnum(t):
			m, err = b.oneField(t, EnumMapping, String, mo.name, "_name", schema.String)
		case t.Kind().IsScalar():
			m, err = b.oneField(t, BoxedMapping, t.Kind(), mo.name, "value", t.Kind().FieldType())
		default:
			return nil, fmt.Errorf("type %s cannot be mapped to Hollow", t)
		}
	}
	if err != nil {
		return nil, err
	}
	if err := b.register(m); err != nil {
		return nil, err
	}
	b.memo[key] = m
	return m, nil
}

// register records the name m maps to, refusing a name already taken by a
// different schema.
func (b *Builder) register(m *Mapping) error {
	name := m.Schema.Name
	if err := checkTypeName(name, m.GoType); err != nil {
		return err
	}
	prev, ok := b.names[name]
	if !ok {
		b.names[name] = m
		b.pending = append(b.pending, m)
		return nil
	}
	if prev.Schema.String() != m.Schema.String() {
		return fmt.Errorf("type name %s is used for two different schemas: %s maps to\n%s\nand %s maps to\n%s",
			name, prev.GoType, prev.Schema, m.GoType, m.Schema)
	}
	return nil
}

func checkTypeName(name string, t Type) error {
	if name == "" {
		return fmt.Errorf("%s maps to a type without a name", t)
	}
	for i, r := range name {
		if !(r == '_' || r >= 'a' && r <= 'z' || r >= 'A' && r <= 'Z' || i > 0 && r >= '0' && r <= '9') {
			return fmt.Errorf("%s maps to type name %q, which is not a valid Hollow type name (letters, digits and _); name it with a type= option or a HollowTypeName method", t, name)
		}
	}
	return nil
}

func (b *Builder) pinShards(name string, n int, by string) error {
	if n <= 0 || n&(n-1) != 0 {
		return fmt.Errorf("%s: shard count %d of type %s is not a positive power of two", by, n, name)
	}
	if prev, ok := b.shards[name]; ok && prev.n != n {
		return fmt.Errorf("type %s has %d shards by %s and %d by %s", name, prev.n, prev.by, n, by)
	}
	b.shards[name] = shardPin{n, by}
	return nil
}

// isEnum reports whether t is a string type that declares HollowEnum.
func isEnum(t Type) bool {
	if t.Kind() != String {
		return false
	}
	_, ok, _ := t.Method(MethodEnum)
	return ok
}

// DefaultTypeName is the name a type maps to without naming options
// (Java's HollowTypeMapper.getDefaultTypeName): a struct's (or enum's) name
// or the name its HollowTypeName method returns, a scalar's boxed type
// name (Integer, Long, String, ...), Date for time.Time, and ListOf<E>,
// SetOf<E> and MapOf<K>To<V> after the default names of the element types.
func DefaultTypeName(t Type, set bool) (string, error) {
	if t.Kind() == Pointer {
		t = t.Elem()
	}
	if t.Kind() == Struct || t.Kind().IsScalar() {
		if v, ok, err := t.Method(MethodTypeName); err != nil {
			return "", err
		} else if ok {
			name, isString := v.(string)
			if !isString {
				return "", fmt.Errorf("%s.%s must return a string", t, MethodTypeName)
			}
			if name != "" {
				return name, nil
			}
		}
	}
	switch k := t.Kind(); {
	case k == Struct:
		if t.Name() == "" {
			return "", fmt.Errorf("anonymous struct %s cannot map to a Hollow type", t)
		}
		return t.Name(), nil
	case isEnum(t):
		return t.Name(), nil
	case k.IsScalar() || k == Bytes || k == Time:
		return k.BoxedName(), nil
	case k == Slice:
		e, err := DefaultTypeName(t.Elem(), false)
		if set {
			return "SetOf" + e, err
		}
		return "ListOf" + e, err
	case k == Map:
		key, err := DefaultTypeName(t.Key(), false)
		if err != nil {
			return "", err
		}
		v, err := DefaultTypeName(t.Elem(), false)
		return "MapOf" + key + "To" + v, err
	}
	return "", fmt.Errorf("type %s cannot be mapped to Hollow", t)
}

func (b *Builder) nameOf(t Type, declared string, set bool) (string, error) {
	if declared != "" {
		return declared, nil
	}
	return DefaultTypeName(t, set)
}

// oneField maps a scalar, []byte, time.Time or enum to a one-field object
// type.
func (b *Builder) oneField(t Type, kind MappingKind, scalar Kind, declared, field string, ft schema.FieldType) (*Mapping, error) {
	name, err := b.nameOf(t, declared, false)
	if err != nil {
		return nil, err
	}
	s, err := schema.Object(name, []schema.Field{{Name: field, Type: ft}})
	if err != nil {
		return nil, err
	}
	return &Mapping{Kind: kind, Schema: s, GoType: t, Scalar: scalar}, nil
}

// element maps the element of a slice, or the key or value of a map,
// named declared if not empty. Elements are never null: a pointer element
// maps as what it points to, and a nil one is refused when added.
func (b *Builder) element(t Type, declared, what string) (*Mapping, error) {
	if t.Kind() == Pointer {
		t = t.Elem()
		if k := t.Kind(); k == Pointer || k == Slice || k == Map || k == Bytes {
			return nil, fmt.Errorf("%s type *%s is not supported", what, t)
		}
	}
	if k := t.Kind(); k == Unsupported || k == Uintptr {
		return nil, fmt.Errorf("%s type %s cannot be mapped to Hollow", what, t)
	}
	return b.mapping(t, mappingOpts{name: declared})
}

func (b *Builder) collection(t Type, mo mappingOpts) (*Mapping, error) {
	name, err := b.nameOf(t, mo.name, mo.set)
	if err != nil {
		return nil, err
	}
	elem, err := b.element(t.Elem(), mo.elemType, "element")
	if err != nil {
		return nil, fmt.Errorf("%s: %w", t, err)
	}
	m := &Mapping{Kind: ListMapping, GoType: t, Elem: elem, Deps: []*Mapping{elem}}
	if !mo.set {
		m.Schema = schema.Schema{Kind: schema.ListKind, Name: name, Element: elem.Schema.Name}
		return m, m.Schema.Validate()
	}
	m.Kind = SetMapping
	m.Schema = schema.Schema{Kind: schema.SetKind, Name: name, Element: elem.Schema.Name, HashKey: hashKey(elem, mo)}
	return m, m.Schema.Validate()
}

func (b *Builder) mapOf(t Type, mo mappingOpts) (*Mapping, error) {
	name, err := b.nameOf(t, mo.name, false)
	if err != nil {
		return nil, err
	}
	k, err := b.element(t.Key(), mo.keyType, "key")
	if err != nil {
		return nil, fmt.Errorf("%s: %w", t, err)
	}
	v, err := b.element(t.Elem(), mo.valueType, "value")
	if err != nil {
		return nil, fmt.Errorf("%s: %w", t, err)
	}
	m := &Mapping{Kind: MapMapping, GoType: t, Elem: k, Value: v, Deps: []*Mapping{k, v}}
	m.Schema = schema.Schema{Kind: schema.MapKind, Name: name, Key: k.Schema.Name, Value: v.Schema.Name, HashKey: hashKey(k, mo)}
	return m, m.Schema.Validate()
}

// hashKey is the hash key of a set or map whose elements (keys) map to
// elem: the one the field declares, or by default (Java's
// getDefaultElementHashKey) the element type's primary key or, for a type
// with a single field that is not a reference, that field.
func hashKey(elem *Mapping, mo mappingOpts) []string {
	if mo.hashSet {
		if mo.hash == "" {
			return nil
		}
		return strings.Split(mo.hash, "+")
	}
	s := elem.Schema
	if s.Kind != schema.ObjectKind {
		return nil
	}
	if len(s.PrimaryKey) > 0 {
		return slices.Clone(s.PrimaryKey)
	}
	if len(s.Fields) == 1 && s.Fields[0].Type != schema.Reference {
		return []string{s.Fields[0].Name}
	}
	return nil
}

// structField is a field of a struct, embedded structs flattened.
type structField struct {
	f     Field
	index []int
	opts  fieldOpts
}

func (b *Builder) object(t Type, declared string) (*Mapping, error) {
	name, err := b.nameOf(t, declared, false)
	if err != nil {
		return nil, err
	}
	var fields []structField
	if err := collectFields(t, nil, &fields); err != nil {
		return nil, err
	}
	m := &Mapping{Kind: ObjectMapping, GoType: t}
	var (
		schemaFields []schema.Field
		primaryKey   []string
		seen         = map[string]string{}
	)
	for _, sf := range fields {
		if prev, dup := seen[sf.opts.name]; dup {
			return nil, fmt.Errorf("struct %s: fields %s and %s both map to field %s", t, prev, sf.f.Name, sf.opts.name)
		}
		seen[sf.opts.name] = sf.f.Name
		b.stack = append(b.stack, stackEntry{t, sf.f.Name})
		fm, field, err := b.field(t, sf)
		b.stack = b.stack[:len(b.stack)-1]
		if err != nil {
			return nil, err
		}
		if fm.Target != nil {
			m.Deps = append(m.Deps, fm.Target)
		}
		if sf.opts.key {
			primaryKey = append(primaryKey, field.Name)
		}
		schemaFields = append(schemaFields, field)
		m.Fields = append(m.Fields, fm)
	}
	if v, ok, err := t.Method(MethodPrimaryKey); err != nil {
		return nil, err
	} else if ok {
		paths, isSlice := v.([]string)
		if !isSlice {
			return nil, fmt.Errorf("%s.%s must return a []string", t, MethodPrimaryKey)
		}
		if len(primaryKey) > 0 {
			return nil, fmt.Errorf("struct %s declares its primary key both with a %s method and with key options", t, MethodPrimaryKey)
		}
		primaryKey = slices.Clone(paths)
	}
	if m.Schema, err = schema.Object(name, schemaFields, primaryKey...); err != nil {
		return nil, fmt.Errorf("struct %s: %w", t, err)
	}
	if v, ok, err := t.Method(MethodNumShards); err != nil {
		return nil, err
	} else if ok {
		n, isInt := v.(int)
		if !isInt {
			return nil, fmt.Errorf("%s.%s must return an int", t, MethodNumShards)
		}
		if err := b.pinShards(name, n, t.String()+"."+MethodNumShards); err != nil {
			return nil, err
		}
	}
	return m, nil
}

// collectFields lists the mapped fields of a struct: exported fields not
// tagged "-", with the fields of embedded structs in place of the embedded
// field (as encoding/json promotes them) unless the tag names it.
func collectFields(t Type, index []int, out *[]structField) error {
	for i := range t.NumField() {
		f := t.Field(i)
		tag, hasTag := f.Tag.Lookup("hollow")
		if tag == "-" {
			continue
		}
		at := append(slices.Clip(index), i)
		if f.Embedded && (!hasTag || strings.TrimSpace(strings.Split(tag, ",")[0]) == "") {
			et := f.Type
			if et.Kind() == Pointer && et.Elem().Kind() == Struct {
				return fmt.Errorf("struct %s: embedded pointer field %s is not supported; embed the struct or name the field", t, f.Name)
			}
			if et.Kind() == Struct {
				if hasTag {
					return fmt.Errorf("struct %s: embedded field %s: options need a field name (its fields are promoted otherwise)", t, f.Name)
				}
				if err := collectFields(et, at, out); err != nil {
					return err
				}
				continue
			}
		}
		if !f.Exported {
			if hasTag {
				return fmt.Errorf("struct %s: field %s has a hollow tag but is not exported", t, f.Name)
			}
			continue
		}
		opts, err := parseTag(tag)
		if err != nil {
			return fmt.Errorf("struct %s: field %s: %w", t, f.Name, err)
		}
		if opts.name == "" {
			opts.name = strings.ToLower(f.Name[:1]) + f.Name[1:]
		}
		*out = append(*out, structField{f: f, index: at, opts: opts})
	}
	return nil
}

// parseTag parses a `hollow` tag: a field name, then options. Unknown
// options are errors.
func parseTag(tag string) (fieldOpts, error) {
	parts := strings.Split(tag, ",")
	o := fieldOpts{name: strings.TrimSpace(parts[0])}
	seen := map[string]bool{}
	for _, part := range parts[1:] {
		part = strings.TrimSpace(part)
		if part == "" {
			continue
		}
		k, v, hasValue := strings.Cut(part, "=")
		k, v = strings.TrimSpace(k), strings.TrimSpace(v)
		if seen[k] {
			return o, fmt.Errorf("option %s given twice", k)
		}
		seen[k] = true
		flag := func(p *bool) error {
			if hasValue {
				return fmt.Errorf("option %s takes no value", k)
			}
			*p = true
			return nil
		}
		value := func(p *string) error {
			if !hasValue || v == "" {
				return fmt.Errorf("option %s needs a value: %s=Name", k, k)
			}
			*p = v
			return nil
		}
		var err error
		switch k {
		case "key":
			if hasValue {
				return o, fmt.Errorf("unknown option %q (keytype= names a map's key type; key alone makes the field part of the primary key)", part)
			}
			o.key = true
		case "inline":
			err = flag(&o.inline)
		case "reference":
			err = flag(&o.reference)
		case "set":
			err = flag(&o.set)
		case "type":
			err = value(&o.typeName)
		case "elemtype":
			err = value(&o.elemType)
		case "keytype":
			err = value(&o.keyType)
		case "valuetype":
			err = value(&o.valueType)
		case "hash":
			if !hasValue {
				return o, errors.New("option hash needs a value: hash=field or hash=a+b.c, or hash= for none")
			}
			o.hashSet = true
			if v != "" {
				o.hash = strings.Split(v, "+")
				for _, p := range o.hash {
					if p == "" {
						return o, fmt.Errorf("option %s has an empty field path", part)
					}
				}
			}
		case "shards":
			if !hasValue {
				return o, errors.New("option shards needs a value: shards=N")
			}
			n, perr := strconv.Atoi(v)
			if perr != nil || n <= 0 || n&(n-1) != 0 {
				return o, fmt.Errorf("option %s: the shard count must be a positive power of two", part)
			}
			o.shards = n
		default:
			return o, fmt.Errorf("unknown option %q", part)
		}
		if err != nil {
			return o, err
		}
	}
	if o.inline && o.reference {
		return o, errors.New("options inline and reference exclude each other")
	}
	return o, nil
}

// field maps one struct field.
func (b *Builder) field(owner Type, sf structField) (FieldMapping, schema.Field, error) {
	o := sf.opts
	fail := func(format string, args ...any) (FieldMapping, schema.Field, error) {
		return FieldMapping{}, schema.Field{}, fmt.Errorf("struct %s: field %s: %s", owner, sf.f.Name, fmt.Sprintf(format, args...))
	}
	fm := FieldMapping{GoName: sf.f.Name, Index: sf.index}
	field := schema.Field{Name: o.name}
	t := sf.f.Type
	if t.Kind() == Pointer {
		fm.Pointer, t = true, t.Elem()
		switch t.Kind() {
		case Pointer, Slice, Map, Bytes:
			return fail("type %s is not supported: a nil %s is already null", sf.f.Type, t.Kind())
		}
	}
	k := t.Kind()
	if k == Unsupported || k == Uintptr {
		return fail("type %s cannot be mapped to Hollow", sf.f.Type)
	}
	isSlice, isMap := k == Slice, k == Map
	switch {
	case o.set && !isSlice:
		return fail("option set applies to slices, not %s", sf.f.Type)
	case o.elemType != "" && !isSlice:
		return fail("option elemtype applies to slices, not %s", sf.f.Type)
	case (o.keyType != "" || o.valueType != "") && !isMap:
		return fail("options keytype and valuetype apply to maps, not %s", sf.f.Type)
	case o.hashSet && !(isSlice && o.set) && !isMap:
		return fail("option hash applies to sets and maps, not %s", sf.f.Type)
	case o.inline && !(k.IsScalar() && !isEnum(t)) && k != Bytes:
		return fail("option inline applies to strings, numbers and booleans, not %s", sf.f.Type)
	case o.reference && k == Bytes:
		return fail("option reference does not apply to []byte, which is always inline")
	case o.shards != 0 && !isSlice && !isMap:
		// As in Java, where @HollowShardLargeType on a field applies to List,
		// Set and Map fields only.
		return fail("option shards applies to slices and maps; pin the shard count of %s with a %s method on the type", sf.f.Type, MethodNumShards)
	}
	// Inline: Java's primitives (a non-pointer number or boolean), []byte,
	// and what the inline option selects.
	inline := k == Bytes || o.inline || (!fm.Pointer && !o.reference && k.IsScalar() && k != String)
	if isEnum(t) {
		inline = false
	}
	if inline {
		if o.typeName != "" {
			return fail("option type applies to referenced fields; %s is inline", sf.f.Type)
		}
		fm.Scalar = k
		field.Type = k.FieldType()
		return fm, field, nil
	}
	mo := mappingOpts{name: o.typeName, set: o.set, elemType: o.elemType, keyType: o.keyType, valueType: o.valueType,
		hashSet: o.hashSet, hash: strings.Join(o.hash, "+")}
	target, err := b.mapping(t, mo)
	if err != nil {
		return FieldMapping{}, schema.Field{}, fmt.Errorf("struct %s: field %s: %w", owner, sf.f.Name, err)
	}
	if o.shards != 0 {
		if err := b.pinShards(target.Schema.Name, o.shards, owner.String()+"."+sf.f.Name); err != nil {
			return FieldMapping{}, schema.Field{}, err
		}
	}
	fm.Target = target
	field.Type, field.ReferencedType = schema.Reference, target.Schema.Name
	return fm, field, nil
}

// validateKeys checks the primary keys and hash keys of the mappings added
// since the last call: every field path must resolve.
func (b *Builder) validateKeys() error {
	pending := b.pending
	b.pending = nil
	lookup := func(name string) (schema.Schema, bool) {
		m, ok := b.names[name]
		if !ok {
			return schema.Schema{}, false
		}
		return m.Schema, true
	}
	for _, m := range pending {
		s := m.Schema
		var owner string
		var paths []string
		switch s.Kind {
		case schema.ObjectKind:
			owner, paths = s.Name, s.PrimaryKey
		case schema.SetKind:
			owner, paths = s.Element, s.HashKey
		case schema.MapKind:
			owner, paths = s.Key, s.HashKey
		}
		for _, p := range paths {
			if _, _, err := keypath.Resolve(lookup, owner, p); err != nil {
				what := "primary key"
				if s.Kind != schema.ObjectKind {
					what = "hash key of " + s.Name
				}
				return fmt.Errorf("%s (%s): %s field path %q: %w", m.GoType, s.Name, what, p, err)
			}
		}
	}
	return nil
}
