// SPDX-License-Identifier: Apache-2.0

package schema

import (
	"bufio"
	"encoding/binary"
	"fmt"
	"io"
	"strings"

	hollowenc "github.com/shadow-technologies/hollow-native/go/internal/encoding"
	"github.com/shadow-technologies/hollow-native/go/internal/javadata"
)

// Kind is the kind of a Hollow type: object, list, set or map.
type Kind uint8

// The kinds of Hollow types. Their values are the type ids Hollow writes in
// blobs for a schema without a primary key or hash key.
const (
	ObjectKind Kind = 0 // records with named fields
	SetKind    Kind = 1 // unordered collections of distinct records
	ListKind   Kind = 2 // ordered collections of records
	MapKind    Kind = 3 // collections of key and value records
)

const (
	setWithHashKeyID    = 4
	mapWithHashKeyID    = 5
	objectWithPrimaryID = 6
)

// FieldType is the type of an object field, named as in Java's
// HollowObjectSchema.FieldType.
type FieldType string

// The types of object fields. Every type but Reference is a scalar stored in
// the record; a Reference field holds the ordinal of a record of the field's
// ReferencedType. The values are the names Java uses, which are also the
// names written in blobs.
const (
	Reference FieldType = "REFERENCE"
	Int       FieldType = "INT"
	Long      FieldType = "LONG"
	Boolean   FieldType = "BOOLEAN"
	Float     FieldType = "FLOAT"
	Double    FieldType = "DOUBLE"
	String    FieldType = "STRING"
	Bytes     FieldType = "BYTES"
)

// Field is one field of an object schema.
type Field struct {
	// Name is the field's name, unique within its schema.
	Name string
	// Type is the field's type.
	Type FieldType
	// ReferencedType names the type a Reference field refers to. It is empty
	// for every other field type.
	ReferencedType string
}

type byteReader interface {
	io.Reader
	io.ByteReader
}

// Schema describes one Hollow type. Which of its fields apply depends on
// Kind: Fields and PrimaryKey apply to objects, Element to lists and sets, Key
// and Value to maps, and HashKey to sets and maps; the others are empty.
//
// The zero Schema is not valid: it is an object schema without a name. Build
// schemas with [Object], [List], [Set] and [Map], or with [Parse], which
// validate them, or check one built by hand with [Schema.Validate].
type Schema struct {
	// Kind is the kind of the type.
	Kind Kind
	// Name is the type's name, unique within a data model.
	Name string
	// PrimaryKey lists the field paths that identify a record of an object
	// type, in key order. It is empty for a type without a primary key.
	PrimaryKey []string
	// Fields lists the fields of an object type, in record order.
	Fields []Field
	// Element names the element type of a list or set.
	Element string
	// Key names the key type of a map.
	Key string
	// Value names the value type of a map.
	Value string
	// HashKey lists the field paths, from the element type of a set or the
	// key type of a map, by which elements or keys are hashed and looked
	// up. It is empty for a set or map hashed by element (key) ordinal.
	HashKey []string
}

// Object returns an object schema with the given fields and primary key
// field paths. It returns an error, and the invalid schema, if
// [Schema.Validate] does.
func Object(name string, fields []Field, primaryKey ...string) (Schema, error) {
	s := Schema{Kind: ObjectKind, Name: name, Fields: append([]Field(nil), fields...), PrimaryKey: append([]string(nil), primaryKey...)}
	return s, s.Validate()
}

// List returns a schema for a list type whose elements are of type element.
// It returns an error if name or element is empty.
func List(name, element string) (Schema, error) {
	s := Schema{Kind: ListKind, Name: name, Element: element}
	return s, s.Validate()
}

// Set returns a schema for a set type whose elements are of type element,
// hashed by the given field paths of the element type, or by element ordinal
// when there are none. It returns an error if name or element is empty.
func Set(name, element string, hashKey ...string) (Schema, error) {
	s := Schema{Kind: SetKind, Name: name, Element: element, HashKey: append([]string(nil), hashKey...)}
	return s, s.Validate()
}

// Map returns a schema for a map type from key records to value records,
// with keys hashed by the given field paths of the key type, or by key
// ordinal when there are none. It returns an error if name, key or value is
// empty.
func Map(name, key, value string, hashKey ...string) (Schema, error) {
	s := Schema{Kind: MapKind, Name: name, Key: key, Value: value, HashKey: append([]string(nil), hashKey...)}
	return s, s.Validate()
}

// Validate returns an error if the schema is not well formed: if it has no
// name or an unknown kind; for an object, if a field has no name, a duplicate
// name or an unknown type, or if a Reference field has no referenced type or
// another field has one; for a list or set, if it has no element type; for a
// map, if it lacks a key or value type. It does not check that referenced
// types exist, nor the key field paths.
func (s Schema) Validate() error {
	if s.Name == "" {
		return fmt.Errorf("hollow schema type name is required")
	}
	switch s.Kind {
	case ObjectKind:
		seen := make(map[string]struct{}, len(s.Fields))
		for _, f := range s.Fields {
			if f.Name == "" {
				return fmt.Errorf("object schema %s has an empty field name", s.Name)
			}
			if _, ok := seen[f.Name]; ok {
				return fmt.Errorf("object schema %s has duplicate field %s", s.Name, f.Name)
			}
			seen[f.Name] = struct{}{}
			if !validFieldType(f.Type) {
				return fmt.Errorf("object schema %s field %s has invalid type %q", s.Name, f.Name, f.Type)
			}
			if f.Type == Reference && f.ReferencedType == "" {
				return fmt.Errorf("object schema %s field %s reference type is required", s.Name, f.Name)
			}
			if f.Type != Reference && f.ReferencedType != "" {
				return fmt.Errorf("object schema %s field %s has reference type for non-reference field", s.Name, f.Name)
			}
		}
	case ListKind, SetKind:
		if s.Element == "" {
			return fmt.Errorf("%s schema %s element type is required", s.Kind, s.Name)
		}
	case MapKind:
		if s.Key == "" || s.Value == "" {
			return fmt.Errorf("map schema %s key and value types are required", s.Name)
		}
	default:
		return fmt.Errorf("unknown schema kind %d", s.Kind)
	}
	return nil
}

// String renders the schema in Hollow's schema DSL, exactly as Java's
// HollowSchema.toString does.
func (s Schema) String() string {
	switch s.Kind {
	case ObjectKind:
		var b strings.Builder
		b.WriteString(s.Name)
		if len(s.PrimaryKey) > 0 {
			b.WriteString(" @PrimaryKey(")
			b.WriteString(strings.Join(s.PrimaryKey, ", "))
			b.WriteString(")")
		}
		b.WriteString(" {\n")
		for _, f := range s.Fields {
			b.WriteString("\t")
			if f.Type == Reference {
				b.WriteString(f.ReferencedType)
			} else {
				b.WriteString(strings.ToLower(string(f.Type)))
			}
			b.WriteString(" ")
			b.WriteString(f.Name)
			b.WriteString(";\n")
		}
		b.WriteString("}")
		return b.String()
	case ListKind:
		return fmt.Sprintf("%s List<%s>;", s.Name, s.Element)
	case SetKind:
		out := fmt.Sprintf("%s Set<%s>", s.Name, s.Element)
		if len(s.HashKey) > 0 {
			out += " @HashKey(" + strings.Join(s.HashKey, ", ") + ")"
		}
		return out + ";"
	case MapKind:
		out := fmt.Sprintf("%s Map<%s,%s>", s.Name, s.Key, s.Value)
		if len(s.HashKey) > 0 {
			out += " @HashKey(" + strings.Join(s.HashKey, ", ") + ")"
		}
		return out + ";"
	default:
		return fmt.Sprintf("%s <unknown>;", s.Name)
	}
}

// ReadBinary decodes a schema in Hollow's blob encoding, as found in the type
// sections of snapshot and delta blobs (Java's HollowSchema.readFrom). It
// returns the reader's error (io.EOF or io.ErrUnexpectedEOF for a truncated
// schema), an error for an unknown schema type id, or the error of
// [Schema.Validate] for a decoded schema that is not well formed.
//
// If r does not implement [io.ByteReader], ReadBinary reads it through a
// buffer and may consume bytes past the end of the schema; give it an
// [io.ByteReader] (such as a [bufio.Reader]) to read further data after it.
func ReadBinary(r io.Reader) (Schema, error) {
	br := ensureByteReader(r)
	id, err := br.ReadByte()
	if err != nil {
		return Schema{}, err
	}
	name, err := javadata.ReadUTF(br)
	if err != nil {
		return Schema{}, err
	}

	s := Schema{Name: name}
	switch id {
	case byte(ObjectKind), objectWithPrimaryID:
		s.Kind = ObjectKind
		if id == objectWithPrimaryID {
			keys, err := readStringList(br)
			if err != nil {
				return Schema{}, err
			}
			s.PrimaryKey = keys
		}
		count, err := readShort(br)
		if err != nil {
			return Schema{}, err
		}
		s.Fields = make([]Field, 0, count)
		for i := 0; i < int(count); i++ {
			fieldName, err := javadata.ReadUTF(br)
			if err != nil {
				return Schema{}, err
			}
			fieldType, err := javadata.ReadUTF(br)
			if err != nil {
				return Schema{}, err
			}
			f := Field{Name: fieldName, Type: FieldType(fieldType)}
			if f.Type == Reference {
				ref, err := javadata.ReadUTF(br)
				if err != nil {
					return Schema{}, err
				}
				f.ReferencedType = ref
			}
			s.Fields = append(s.Fields, f)
		}
	case byte(ListKind):
		s.Kind = ListKind
		s.Element, err = javadata.ReadUTF(br)
	case byte(SetKind), setWithHashKeyID:
		s.Kind = SetKind
		s.Element, err = javadata.ReadUTF(br)
		if err == nil && id == setWithHashKeyID {
			s.HashKey, err = readStringList(br)
		}
	case byte(MapKind), mapWithHashKeyID:
		s.Kind = MapKind
		s.Key, err = javadata.ReadUTF(br)
		if err == nil {
			s.Value, err = javadata.ReadUTF(br)
		}
		if err == nil && id == mapWithHashKeyID {
			s.HashKey, err = readStringList(br)
		}
	default:
		return Schema{}, fmt.Errorf("unrecognized hollow schema type id %d", id)
	}
	if err != nil {
		return Schema{}, err
	}
	return s, s.Validate()
}

// WriteBinary encodes a schema in Hollow's blob encoding (Java's
// HollowSchema.writeTo). It returns an error, writing nothing, if
// [Schema.Validate] does, and otherwise the writer's error.
func WriteBinary(w io.Writer, s Schema) error {
	if err := s.Validate(); err != nil {
		return err
	}
	bw, ok := w.(io.ByteWriter)
	if !ok {
		bw = byteWriter{w: w}
	}

	if err := bw.WriteByte(s.schemaTypeID()); err != nil {
		return err
	}
	if err := javadata.WriteUTF(w, s.Name); err != nil {
		return err
	}
	switch s.Kind {
	case ObjectKind:
		if len(s.PrimaryKey) > 0 {
			if err := writeStringList(bw, w, s.PrimaryKey); err != nil {
				return err
			}
		}
		if len(s.Fields) > 0xffff {
			return fmt.Errorf("object schema %s has %d fields, exceeds 65535", s.Name, len(s.Fields))
		}
		var buf [2]byte
		binary.BigEndian.PutUint16(buf[:], uint16(len(s.Fields)))
		if _, err := w.Write(buf[:]); err != nil {
			return err
		}
		for _, f := range s.Fields {
			if err := javadata.WriteUTF(w, f.Name); err != nil {
				return err
			}
			if err := javadata.WriteUTF(w, string(f.Type)); err != nil {
				return err
			}
			if f.Type == Reference {
				if err := javadata.WriteUTF(w, f.ReferencedType); err != nil {
					return err
				}
			}
		}
	case ListKind:
		return javadata.WriteUTF(w, s.Element)
	case SetKind:
		if err := javadata.WriteUTF(w, s.Element); err != nil {
			return err
		}
		if len(s.HashKey) > 0 {
			return writeStringList(bw, w, s.HashKey)
		}
	case MapKind:
		if err := javadata.WriteUTF(w, s.Key); err != nil {
			return err
		}
		if err := javadata.WriteUTF(w, s.Value); err != nil {
			return err
		}
		if len(s.HashKey) > 0 {
			return writeStringList(bw, w, s.HashKey)
		}
	}
	return nil
}

func (s Schema) schemaTypeID() byte {
	switch s.Kind {
	case ObjectKind:
		if len(s.PrimaryKey) > 0 {
			return objectWithPrimaryID
		}
		return byte(ObjectKind)
	case SetKind:
		if len(s.HashKey) > 0 {
			return setWithHashKeyID
		}
		return byte(SetKind)
	case ListKind:
		return byte(ListKind)
	case MapKind:
		if len(s.HashKey) > 0 {
			return mapWithHashKeyID
		}
		return byte(MapKind)
	default:
		return 0xff
	}
}

func readStringList(r io.ByteReader) ([]string, error) {
	count, err := hollowenc.ReadVInt(r)
	if err != nil {
		return nil, err
	}
	if count < 0 {
		return nil, fmt.Errorf("negative string list count %d", count)
	}
	out := make([]string, 0, count)
	for i := int32(0); i < count; i++ {
		s, err := javadata.ReadUTF(asReader(r))
		if err != nil {
			return nil, err
		}
		out = append(out, s)
	}
	return out, nil
}

func writeStringList(bw io.ByteWriter, w io.Writer, values []string) error {
	if err := hollowenc.WriteVInt(bw, int32(len(values))); err != nil {
		return err
	}
	for _, v := range values {
		if err := javadata.WriteUTF(w, v); err != nil {
			return err
		}
	}
	return nil
}

func readShort(r io.Reader) (uint16, error) {
	var buf [2]byte
	if _, err := io.ReadFull(r, buf[:]); err != nil {
		return 0, err
	}
	return binary.BigEndian.Uint16(buf[:]), nil
}

func ensureByteReader(r io.Reader) byteReader {
	if br, ok := r.(io.ByteReader); ok {
		return struct {
			io.Reader
			io.ByteReader
		}{Reader: r, ByteReader: br}
	}
	return bufio.NewReader(r)
}

func asReader(r io.ByteReader) io.Reader {
	if rr, ok := r.(io.Reader); ok {
		return rr
	}
	return byteReaderOnly{r: r}
}

type byteReaderOnly struct {
	r io.ByteReader
}

func (r byteReaderOnly) Read(p []byte) (int, error) {
	if len(p) == 0 {
		return 0, nil
	}
	b, err := r.r.ReadByte()
	if err != nil {
		return 0, err
	}
	p[0] = b
	return 1, nil
}

type byteWriter struct {
	w io.Writer
}

func (w byteWriter) WriteByte(b byte) error {
	_, err := w.w.Write([]byte{b})
	return err
}

// String returns the lower-case name of the kind ("object", "set", "list" or
// "map"), or "kind(N)" for an unknown kind.
func (k Kind) String() string {
	switch k {
	case ObjectKind:
		return "object"
	case SetKind:
		return "set"
	case ListKind:
		return "list"
	case MapKind:
		return "map"
	default:
		return fmt.Sprintf("kind(%d)", k)
	}
}

func validFieldType(t FieldType) bool {
	switch t {
	case Reference, Int, Long, Boolean, Float, Double, String, Bytes:
		return true
	default:
		return false
	}
}
