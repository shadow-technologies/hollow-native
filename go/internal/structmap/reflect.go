// SPDX-License-Identifier: Apache-2.0

package structmap

import (
	"fmt"
	"reflect"
	"time"
)

// Reflect returns the mapping's view of a reflected type.
func Reflect(t reflect.Type) Type { return reflectType{t} }

type reflectType struct{ t reflect.Type }

var (
	timeType  = reflect.TypeFor[time.Time]()
	errorType = reflect.TypeFor[error]()
)

func (r reflectType) Kind() Kind {
	if r.t == timeType {
		return Time
	}
	switch r.t.Kind() {
	case reflect.Bool:
		return Bool
	case reflect.Int:
		return Int
	case reflect.Int8:
		return Int8
	case reflect.Int16:
		return Int16
	case reflect.Int32:
		return Int32
	case reflect.Int64:
		return Int64
	case reflect.Uint:
		return Uint
	case reflect.Uint8:
		return Uint8
	case reflect.Uint16:
		return Uint16
	case reflect.Uint32:
		return Uint32
	case reflect.Uint64:
		return Uint64
	case reflect.Uintptr:
		return Uintptr
	case reflect.Float32:
		return Float32
	case reflect.Float64:
		return Float64
	case reflect.String:
		return String
	case reflect.Slice:
		if r.t.Elem().Kind() == reflect.Uint8 {
			return Bytes
		}
		return Slice
	case reflect.Map:
		return Map
	case reflect.Struct:
		return Struct
	case reflect.Pointer:
		return Pointer
	}
	return Unsupported
}

func (r reflectType) Name() string   { return r.t.Name() }
func (r reflectType) String() string { return r.t.String() }
func (r reflectType) ID() any        { return r.t }
func (r reflectType) Elem() Type     { return reflectType{r.t.Elem()} }
func (r reflectType) Key() Type      { return reflectType{r.t.Key()} }
func (r reflectType) NumField() int  { return r.t.NumField() }

func (r reflectType) Field(i int) Field {
	f := r.t.Field(i)
	return Field{Name: f.Name, Exported: f.IsExported(), Embedded: f.Anonymous, Tag: f.Tag, Type: reflectType{f.Type}}
}

// Method calls the method on the type's zero value (through a pointer to
// it for a pointer receiver).
func (r reflectType) Method(name string) (result any, ok bool, err error) {
	recv := reflect.New(r.t) // *T has the methods of T and *T
	m := recv.MethodByName(name)
	if !m.IsValid() {
		return nil, false, nil
	}
	mt := m.Type()
	if mt.NumIn() != 0 || mt.NumOut() > 1 {
		return nil, true, fmt.Errorf("%s.%s must take no arguments and return at most one result, it is %s", r.t, name, mt)
	}
	if mt.NumOut() == 1 && mt.Out(0) == errorType {
		return nil, true, fmt.Errorf("%s.%s must not return an error", r.t, name)
	}
	if r.t.Kind() == reflect.Pointer || r.t.Kind() == reflect.Interface {
		return nil, true, fmt.Errorf("%s: methods are read from a struct or scalar type", r.t)
	}
	defer func() {
		if p := recover(); p != nil {
			result, err = nil, fmt.Errorf("%s.%s panicked on the zero value: %v", r.t, name, p)
		}
	}()
	out := m.Call(nil)
	if len(out) == 0 {
		return nil, true, nil
	}
	v := out[0]
	switch {
	case v.Kind() == reflect.String:
		return v.String(), true, nil
	case v.Kind() == reflect.Int:
		return int(v.Int()), true, nil
	case v.Kind() == reflect.Slice && v.Type().Elem().Kind() == reflect.String:
		s := make([]string, v.Len())
		for i := range s {
			s[i] = v.Index(i).String()
		}
		return s, true, nil
	}
	return nil, true, fmt.Errorf("%s.%s returns %s; it must return a string, a []string or an int", r.t, name, v.Type())
}
