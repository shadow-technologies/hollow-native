// SPDX-License-Identifier: Apache-2.0

package write

import (
	"cmp"
	"fmt"
	"math"
	"reflect"
	"slices"
	"sync"
	"time"

	"github.com/shadow-technologies/hollow-native/go/internal/structmap"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// recordAdder is what records are added to: an Engine or a
// FlatRecordWriter.
type recordAdder interface {
	AddObject(*ObjectRecord) (int32, error)
	AddList(typeName string, elements []Ref) (int32, error)
	AddSet(typeName string, elements []Ref) (int32, error)
	AddMap(typeName string, entries []MapEntry) (int32, error)
}

// AddStruct adds a struct, and every record it references, registering
// the types it maps to on first use, and returns the struct's ordinal
// (Java's HollowObjectMapper.add). See StructSchemas for the mapping. A
// value the mapping cannot store unchanged (see StructSchemas) is an
// error; records the struct references that were added before that value
// was reached stay added.
func AddStruct(engine *Engine, value any) (int32, error) {
	phase := engine.phase.Load()
	m, v, err := structValue(value)
	if err != nil {
		return -1, err
	}
	if err := engine.registerMapping(m); err != nil {
		return -1, err
	}
	// Every record is added in the phase of the cycle the struct's add
	// started in, so that an add overlapping a write or the end of the cycle
	// (a misuse) is refused instead of being split over two cycles.
	return m.top.write(cycleAdder{engine, phase}, v)
}

// cycleAdder adds records to an engine in one phase of its cycle: once the
// engine has started writing, or has moved to the next cycle, every add is
// refused with ErrNotAcceptingRecords (see typeState.addIn).
type cycleAdder struct {
	engine *Engine
	phase  uint64
}

func (a cycleAdder) AddObject(r *ObjectRecord) (int32, error) {
	return a.engine.addObject(r, a.phase)
}

func (a cycleAdder) AddList(typeName string, elements []Ref) (int32, error) {
	return a.engine.addList(typeName, elements, a.phase)
}

func (a cycleAdder) AddSet(typeName string, elements []Ref) (int32, error) {
	return a.engine.addSet(typeName, elements, a.phase)
}

func (a cycleAdder) AddMap(typeName string, entries []MapEntry) (int32, error) {
	return a.engine.addMap(typeName, entries, a.phase)
}

// FlatRecordFromStruct returns a struct and every record it references as
// a flat record, registering the types it maps to in engine on first use.
func FlatRecordFromStruct(engine *Engine, value any) (*FlatRecord, error) {
	m, v, err := structValue(value)
	if err != nil {
		return nil, err
	}
	if err := engine.registerMapping(m); err != nil {
		return nil, err
	}
	w := NewFlatRecordWriter(engine)
	if _, err := m.top.write(w, v); err != nil {
		return nil, err
	}
	return w.Generate()
}

// RegisterStructTypes registers in engine the types the given structs map
// to, with the shard counts they pin, without adding records (Java's
// HollowObjectMapper.initializeTypeState). The structs are mapped together,
// so a type name two of them map to different schemas is an error.
func RegisterStructTypes(engine *Engine, prototypes ...any) error {
	b := structmap.NewBuilder()
	for _, p := range prototypes {
		if _, err := addPrototype(b, p); err != nil {
			return err
		}
	}
	for _, s := range b.Schemas() {
		if err := engine.addMappedType(s, b.NumShards(s.Name)); err != nil {
			return err
		}
	}
	return nil
}

// StructSchema returns the object schema a struct type maps to; see
// StructSchemas.
func StructSchema(prototype any) (schema.Schema, error) {
	m, _, err := structValue(prototype)
	if err != nil {
		return schema.Schema{}, err
	}
	return m.top.schema, nil
}

// StructSchemas returns the schemas of the types the given struct types
// map to, every type after the types it references and each type once.
// It is an error for two different schemas to have the same name, for a
// type to reference itself (Hollow has no circular references), and for a
// `hollow` tag to hold an unknown option.
//
// # Structs
//
// A struct maps to an object type named after it (Java's class name), or
// by its HollowTypeName method. Each exported field becomes a field, in
// order, named by its `hollow` tag or else by its Go name with a lower-case
// first letter; unexported fields and fields tagged "-" are left out
// (Java's transient and @HollowTransient). The fields of an embedded
// struct are promoted, as encoding/json does. Methods declare what Java's
// class annotations declare:
//
//	func (Movie) HollowTypeName() string     // @HollowTypeName(name=...)
//	func (Movie) HollowPrimaryKey() []string // @HollowPrimaryKey(fields=...), field paths
//	func (Movie) HollowNumShards() int       // @HollowShardLargeType(numShards=...)
//
// The key tag option is the short form of HollowPrimaryKey: the fields
// tagged key form the primary key, in field order.
//
// # Fields
//
// Each Go type has the default of the corresponding Java type, so that a
// Go struct maps to the schema Java's HollowObjectMapper derives from the
// corresponding class:
//
//	Go field                  Java field          Hollow field (default)
//	int32                     int                 int
//	int16, int8               short, byte         int
//	uint16                    char                int
//	uint8                     (none)              int
//	int64                     long                long
//	int, uint32, uint64, uint (none)              long
//	bool                      boolean             boolean
//	float32, float64          float, double       float, double
//	string, *string           String              reference to String { string value; }
//	*int32                    Integer             reference to Integer { int value; }
//	*int64, *bool, ...        Long, Boolean, ...  reference to Long, Boolean, ... (see below)
//	[]byte                    byte[]              bytes
//	time.Time, *time.Time     Date                reference to Date { long value; } (milliseconds)
//	an enum string type       an enum             reference to <Type> { string _name; }
//	struct, *struct           a class             reference to the struct's type
//	[]E                       List<E>             reference to ListOf<E>
//	[]E with option set       Set<E>              reference to SetOf<E>
//	map[K]V                   Map<K,V>            reference to MapOf<K>To<V>
//
// The boxed type of a referenced scalar is named after the Java type:
// Integer (int32, uint8), Long (int64, int, uint32, uint64, uint), Short
// (int16), Byte (int8), Character (uint16), Boolean, Float, Double and
// String, each with one field named value. A string type with a method
// HollowEnum() is an enum. uintptr, arrays, channels, functions, interfaces
// and complex numbers are refused.
//
// Null: a nil pointer, slice or map, and a nil []byte, is null. A field
// that is not a pointer is never null.
//
// Values are stored unchanged or refused when added: an int32 field holding
// math.MinInt32, or an int64 or int field holding math.MinInt64, is refused
// (Hollow stores those values as null; use a nil pointer for null, Java
// would store null silently); a uint64 or uint above math.MaxInt64 is
// refused; a time.Time with a sub-millisecond part is refused (Date holds
// milliseconds). Unlike Java's object mapper, a NaN float or double is
// stored as NaN (Java stores null for NaN in primitive fields), and the
// minimum int16, int8 and uint16 values are stored as themselves (Java
// stores null for Short.MIN_VALUE, Byte.MIN_VALUE and '\u0000').
//
// # Tag options
//
// `hollow:"name,option,..."`, the options being:
//
//	key            the field is part of the primary key (in field order)
//	inline         store a string, or a pointer to a scalar, in the record
//	               (Java's @HollowInline); a nil pointer is null
//	reference      reference a scalar as its boxed type instead of storing
//	               it in the record (an int32 as Integer, never null)
//	type=Name      name the referenced type (@HollowTypeName on a field)
//	set            map a slice to a set
//	elemtype=Name  name the element type of a slice (@HollowCollectionTypeName)
//	keytype=Name   name the key type of a map (@HollowMapTypeName)
//	valuetype=Name name the value type of a map (@HollowMapTypeName)
//	hash=a+b.c     the hash key of a set or map, field paths joined with +
//	               (@HollowHashKey); hash= declares none
//	shards=N       pin the shard count of the collection type a slice or
//	               map references (@HollowShardLargeType on a field, which
//	               Java also applies to collections only)
//
// # Collections
//
// A collection is named after the default names of its element types
// (ListOfMovie, SetOfString, MapOfStringToLong) unless type= names it;
// elemtype=, keytype= and valuetype= rename the element types only.
// Elements are never null: a pointer element maps as what it points to,
// and a nil one is refused when added. A set or map whose elements (keys)
// map to an object type is hashed, by default, by that type's primary key
// or, for a type with a single field that is not a reference (the boxed
// types, Date, enums), by that field, as Java's object mapper does.
func StructSchemas(prototypes ...any) ([]schema.Schema, error) {
	b := structmap.NewBuilder()
	for _, p := range prototypes {
		if _, err := addPrototype(b, p); err != nil {
			return nil, err
		}
	}
	return b.Schemas(), nil
}

func addPrototype(b *structmap.Builder, value any) (*structmap.Mapping, error) {
	t := reflect.TypeOf(value)
	if t == nil {
		return nil, fmt.Errorf("expected a struct, got nil")
	}
	if t.Kind() == reflect.Pointer {
		t = t.Elem()
	}
	return b.Add(structmap.Reflect(t))
}

// rootMapping is the mapping of one struct type, with everything needed to
// write its values.
type rootMapping struct {
	top     *typeMapping
	schemas []schema.Schema
	shards  map[string]int
}

var rootMappings sync.Map // reflect.Type -> *rootMapping or error

type mappingError struct{ err error }

func structValue(value any) (*rootMapping, reflect.Value, error) {
	v := reflect.ValueOf(value)
	for v.Kind() == reflect.Pointer {
		if v.IsNil() {
			return nil, reflect.Value{}, fmt.Errorf("expected a struct, got a nil %s", v.Type())
		}
		v = v.Elem()
	}
	if v.Kind() != reflect.Struct {
		return nil, reflect.Value{}, fmt.Errorf("expected a struct, got %v", reflect.TypeOf(value))
	}
	t := v.Type()
	if cached, ok := rootMappings.Load(t); ok {
		if me, isErr := cached.(mappingError); isErr {
			return nil, reflect.Value{}, me.err
		}
		return cached.(*rootMapping), v, nil
	}
	b := structmap.NewBuilder()
	m, err := b.Add(structmap.Reflect(t))
	if err != nil {
		rootMappings.Store(t, mappingError{err})
		return nil, reflect.Value{}, err
	}
	root := &rootMapping{schemas: b.Schemas(), shards: map[string]int{}}
	for _, s := range root.schemas {
		if n := b.NumShards(s.Name); n > 0 {
			root.shards[s.Name] = n
		}
	}
	root.top = newTypeMapping(m, map[*structmap.Mapping]*typeMapping{})
	actual, _ := rootMappings.LoadOrStore(t, root)
	return actual.(*rootMapping), v, nil
}

// typeMapping writes values of a Go type as records of a Hollow type.
type typeMapping struct {
	kind   structmap.MappingKind
	schema schema.Schema
	scalar structmap.Kind // Boxed, Enum and Date values
	fields []fieldWriter
	elem   *typeMapping // list and set element, map key
	value  *typeMapping // map value
	pool   sync.Pool    // *ObjectRecord, for object kinds
}

// fieldWriter writes one struct field.
type fieldWriter struct {
	goName  string
	index   int   // the field, when path is nil
	path    []int // a field of an embedded struct
	pointer bool
	scalar  structmap.Kind // an inline field
	target  *typeMapping   // a reference
}

func newTypeMapping(m *structmap.Mapping, done map[*structmap.Mapping]*typeMapping) *typeMapping {
	if tm, ok := done[m]; ok {
		return tm
	}
	tm := &typeMapping{kind: m.Kind, schema: m.Schema, scalar: m.Scalar}
	done[m] = tm
	for _, f := range m.Fields {
		fw := fieldWriter{goName: f.GoName, pointer: f.Pointer, scalar: f.Scalar}
		if len(f.Index) == 1 {
			fw.index = f.Index[0]
		} else {
			fw.path = f.Index
		}
		if f.Target != nil {
			fw.target = newTypeMapping(f.Target, done)
		}
		tm.fields = append(tm.fields, fw)
	}
	if m.Elem != nil {
		tm.elem = newTypeMapping(m.Elem, done)
	}
	if m.Value != nil {
		tm.value = newTypeMapping(m.Value, done)
	}
	if m.Schema.Kind == schema.ObjectKind {
		layout := newObjectLayout(m.Schema)
		tm.pool.New = func() any { return newObjectRecord(layout) }
	}
	return tm
}

// registerMapping registers the types of a mapping, once per engine.
func (e *Engine) registerMapping(m *rootMapping) error {
	if _, ok := e.structTypes.Load(m); ok {
		return nil
	}
	for _, s := range m.schemas {
		if err := e.addMappedType(s, m.shards[s.Name]); err != nil {
			return err
		}
	}
	e.structTypes.Store(m, true)
	return nil
}

func (e *Engine) addMappedType(s schema.Schema, numShards int) error {
	if numShards > 0 {
		return e.AddTypeWithShards(s, int32(numShards))
	}
	return e.AddType(s)
}

// write adds the value and every record it references, and returns its
// ordinal.
func (m *typeMapping) write(a recordAdder, v reflect.Value) (int32, error) {
	switch m.kind {
	case structmap.ObjectMapping:
		return m.writeStruct(a, v)
	case structmap.BoxedMapping, structmap.EnumMapping, structmap.DateMapping:
		r := m.pool.Get().(*ObjectRecord)
		defer m.pool.Put(r)
		r.Reset()
		if err := setScalar(r, 0, m.scalar, v); err != nil {
			return -1, fmt.Errorf("%s: %w", m.schema.Name, err)
		}
		return a.AddObject(r)
	case structmap.ListMapping, structmap.SetMapping:
		refs := make([]Ref, v.Len())
		for i := range refs {
			o, err := m.elem.writeElement(a, v.Index(i))
			if err != nil {
				return -1, fmt.Errorf("%s element %d: %w", m.schema.Name, i, err)
			}
			refs[i] = Ref(o)
		}
		if m.kind == structmap.ListMapping {
			return a.AddList(m.schema.Name, refs)
		}
		return a.AddSet(m.schema.Name, refs)
	default:
		keys := v.MapKeys()
		sortMapKeys(keys)
		entries := make([]MapEntry, len(keys))
		for i, k := range keys {
			ko, err := m.elem.writeElement(a, k)
			if err != nil {
				return -1, fmt.Errorf("%s key: %w", m.schema.Name, err)
			}
			vo, err := m.value.writeElement(a, v.MapIndex(k))
			if err != nil {
				return -1, fmt.Errorf("%s value: %w", m.schema.Name, err)
			}
			entries[i] = MapEntry{Key: Ref(ko), Value: Ref(vo)}
		}
		return a.AddMap(m.schema.Name, entries)
	}
}

// writeElement writes a collection element, which must not be nil.
func (m *typeMapping) writeElement(a recordAdder, v reflect.Value) (int32, error) {
	if v.Kind() == reflect.Pointer {
		if v.IsNil() {
			return -1, fmt.Errorf("nil element: elements of %s cannot be null", m.schema.Name)
		}
		v = v.Elem()
	}
	return m.write(a, v)
}

func (fw *fieldWriter) value(v reflect.Value) reflect.Value {
	if fw.path == nil {
		return v.Field(fw.index)
	}
	return v.FieldByIndex(fw.path)
}

func (m *typeMapping) writeStruct(a recordAdder, v reflect.Value) (int32, error) {
	// References are written first, each with records of its own.
	var refsBuf [8]int32
	refs := refsBuf[:0]
	for i := range m.fields {
		fw := &m.fields[i]
		if fw.target == nil {
			continue
		}
		f := fw.value(v)
		ordinal := int32(-1)
		if !isNilValue(f) {
			if f.Kind() == reflect.Pointer {
				f = f.Elem()
			}
			var err error
			if ordinal, err = fw.target.write(a, f); err != nil {
				return -1, fmt.Errorf("%s.%s: %w", m.schema.Name, fw.goName, err)
			}
		}
		refs = append(refs, ordinal)
	}
	r := m.pool.Get().(*ObjectRecord)
	defer m.pool.Put(r)
	r.Reset()
	ref := 0
	for i := range m.fields {
		fw := &m.fields[i]
		if fw.target != nil {
			r.setReference(i, refs[ref])
			ref++
			continue
		}
		f := fw.value(v)
		if fw.pointer {
			if f.IsNil() {
				continue
			}
			f = f.Elem()
		}
		if err := setScalar(r, i, fw.scalar, f); err != nil {
			return -1, fmt.Errorf("%s.%s: %w", m.schema.Name, fw.goName, err)
		}
	}
	return a.AddObject(r)
}

func isNilValue(v reflect.Value) bool {
	switch v.Kind() {
	case reflect.Pointer, reflect.Slice, reflect.Map:
		return v.IsNil()
	}
	return false
}

// setScalar stores f, of Go kind k, in field i, refusing a value the field
// would not hold unchanged.
func setScalar(r *ObjectRecord, i int, k structmap.Kind, f reflect.Value) error {
	switch k {
	case structmap.Int32:
		x := f.Int()
		if x == math.MinInt32 {
			return fmt.Errorf("value %d is Hollow's null value for an int field; use a nil pointer for null", x)
		}
		r.setInt(i, int32(x))
	case structmap.Int8, structmap.Int16:
		r.setInt(i, int32(f.Int()))
	case structmap.Uint8, structmap.Uint16:
		r.setInt(i, int32(f.Uint()))
	case structmap.Int, structmap.Int64:
		x := f.Int()
		if x == math.MinInt64 {
			return fmt.Errorf("value %d is Hollow's null value for a long field; use a nil pointer for null", x)
		}
		r.setLong(i, x)
	case structmap.Uint32:
		r.setLong(i, int64(f.Uint()))
	case structmap.Uint, structmap.Uint64:
		x := f.Uint()
		if x > math.MaxInt64 {
			return fmt.Errorf("value %d does not fit in a long field", x)
		}
		r.setLong(i, int64(x))
	case structmap.Bool:
		r.setBoolean(i, f.Bool())
	case structmap.Float32:
		r.setFloat(i, float32(f.Float()))
	case structmap.Float64:
		r.setDouble(i, f.Float())
	case structmap.String:
		r.setString(i, f.String())
	case structmap.Bytes:
		r.setBytes(i, f.Bytes())
	case structmap.Time:
		if !f.CanInterface() {
			return fmt.Errorf("a time.Time promoted from an unexported embedded struct cannot be read")
		}
		t := f.Interface().(time.Time)
		ms := t.UnixMilli()
		if t.Nanosecond()%int(time.Millisecond) != 0 {
			return fmt.Errorf("time %s has a sub-millisecond part, which a Date (milliseconds) cannot hold; truncate it with Truncate(time.Millisecond)", t)
		}
		if ms == math.MinInt64 {
			return fmt.Errorf("time %s is Hollow's null value for a long field", t)
		}
		r.setLong(i, ms)
	default:
		return fmt.Errorf("unsupported kind %s", k)
	}
	return nil
}

// sortMapKeys orders keys of basic kinds, so that a map's records are added
// in the same order every time.
func sortMapKeys(keys []reflect.Value) {
	if len(keys) < 2 {
		return
	}
	switch keys[0].Kind() {
	case reflect.String:
		slices.SortFunc(keys, func(a, b reflect.Value) int { return cmp.Compare(a.String(), b.String()) })
	case reflect.Int, reflect.Int8, reflect.Int16, reflect.Int32, reflect.Int64:
		slices.SortFunc(keys, func(a, b reflect.Value) int { return cmp.Compare(a.Int(), b.Int()) })
	case reflect.Uint, reflect.Uint8, reflect.Uint16, reflect.Uint32, reflect.Uint64:
		slices.SortFunc(keys, func(a, b reflect.Value) int { return cmp.Compare(a.Uint(), b.Uint()) })
	case reflect.Float32, reflect.Float64:
		slices.SortFunc(keys, func(a, b reflect.Value) int { return cmp.Compare(a.Float(), b.Float()) })
	}
}
