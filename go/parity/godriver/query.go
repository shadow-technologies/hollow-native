// SPDX-License-Identifier: Apache-2.0

package godriver

import (
	"bufio"
	"bytes"
	"encoding/json"
	"fmt"
	"os"
	"sort"
	"strings"

	"github.com/shadow-technologies/hollow-native/go/index"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

type querySpec struct {
	Kind   string   `json:"kind"`
	Type   string   `json:"type"`
	Fields []string `json:"fields"`
	Select string   `json:"select"`
	Match  []string `json:"match"`
	Keys   [][]any  `json:"keys"`
}

// query --blobs DIR --queries FILE --out FILE [--filter FILE] STEP...
func query(a arguments) error {
	blobs, err := a.require("blobs")
	if err != nil {
		return err
	}
	queriesPath, err := a.require("queries")
	if err != nil {
		return err
	}
	outPath, err := a.require("out")
	if err != nil {
		return err
	}
	s, err := newSession(blobs, a.flags["filter"])
	if err != nil {
		return err
	}
	for _, step := range a.positional {
		if err := s.apply(step); err != nil {
			return fmt.Errorf("step %s: %w", step, err)
		}
	}
	data, err := os.ReadFile(queriesPath)
	if err != nil {
		return err
	}
	var spec struct {
		Queries []querySpec `json:"queries"`
	}
	dec := json.NewDecoder(bytes.NewReader(data))
	dec.UseNumber()
	if err := dec.Decode(&spec); err != nil {
		return err
	}

	var out bytes.Buffer
	w := bufio.NewWriter(&out)
	w.WriteString("#hollow-parity-query v1\n")
	for n, q := range spec.Queries {
		if q.Kind == "setFind" || q.Kind == "mapFind" {
			fmt.Fprintf(w, "query %d %s %s\n", n, q.Kind, q.Type)
			if err := findByHashKey(w, s.engine, q); err != nil {
				return err
			}
			continue
		}
		fields := q.Fields
		if q.Kind == "hash" {
			fields = q.Match
		}
		types := make([]schema.FieldType, len(fields))
		for i, path := range fields {
			typ, err := fieldPathType(s.engine, q.Type, path)
			if err != nil {
				return err
			}
			types[i] = typ
		}
		fmt.Fprintf(w, "query %d %s %s %s\n", n, q.Kind, q.Type, strings.Join(fields, ","))
		switch q.Kind {
		case "primaryKey":
			idx, err := index.NewUniqueKey(s.engine, q.Type, fields...)
			if err != nil {
				return err
			}
			fmt.Fprintf(w, "duplicates %t\n", idx.ContainsDuplicates())
			for _, key := range q.Keys {
				values, err := keyValues(key, types)
				if err != nil {
					return err
				}
				ordinal, ok := idx.Find(values...)
				if !ok {
					ordinal = -1
				}
				fmt.Fprintf(w, "%s -> %d\n", keyText(key), ordinal)
			}
		case "hash":
			idx, err := index.NewHashIndex(s.engine, q.Type, q.Select, fields...)
			if err != nil {
				return err
			}
			for _, key := range q.Keys {
				values, err := keyValues(key, types)
				if err != nil {
					return err
				}
				ordinals := append([]int32(nil), idx.FindOrdinals(values...)...)
				sort.Slice(ordinals, func(i, j int) bool { return ordinals[i] < ordinals[j] })
				parts := make([]string, len(ordinals))
				for i, o := range ordinals {
					parts[i] = fmt.Sprint(o)
				}
				fmt.Fprintf(w, "%s -> [%s]\n", keyText(key), strings.Join(parts, ","))
			}
		default:
			return fmt.Errorf("unknown query kind %q", q.Kind)
		}
	}
	if err := w.Flush(); err != nil {
		return err
	}
	return os.WriteFile(outPath, out.Bytes(), 0o644)
}

// findByHashKey looks each key up, by the type's hash key, in every
// populated set (FindElement) or map (FindEntry) of the type, and lists the
// records it was found in.
func findByHashKey(w *bufio.Writer, engine read.Engine, q querySpec) error {
	typ, ok := engine.Type(q.Type)
	if !ok {
		return fmt.Errorf("type %s not found", q.Type)
	}
	var key *read.HashKey
	switch {
	case q.Kind == "setFind" && typ.Set != nil:
		key = typ.Set.HashKey()
	case q.Kind == "mapFind" && typ.Map != nil:
		key = typ.Map.HashKey()
	default:
		return fmt.Errorf("%s: %s is a %s type", q.Kind, q.Type, typ.Schema.Kind)
	}
	types := make([]schema.FieldType, key.NumFields())
	for i := range types {
		types[i] = key.FieldType(i)
	}
	for _, k := range q.Keys {
		var found []string
		if key != nil {
			values, err := keyValues(k, types)
			if err != nil {
				return err
			}
			if typ.Set != nil {
				for o := range typ.Set.Ordinals() {
					if e, ok := typ.Set.FindElement(o, values...); ok {
						found = append(found, fmt.Sprintf("%d:%d", o, e))
					}
				}
			} else {
				for o := range typ.Map.Ordinals() {
					if ko, vo, ok := typ.Map.FindEntry(o, values...); ok {
						found = append(found, fmt.Sprintf("%d:%d=%d", o, ko, vo))
					}
				}
			}
		}
		fmt.Fprintf(w, "%s -> [%s]\n", keyText(k), strings.Join(found, ","))
	}
	return nil
}

// fieldPathType resolves the scalar type a dotted field path ends at. Like
// Hollow's PrimaryKey, a path ending at a reference to a single-field type
// auto-expands into that field.
func fieldPathType(engine read.Engine, typeName, path string) (schema.FieldType, error) {
	parts := strings.Split(path, ".")
	for i := 0; ; i++ {
		typ, ok := engine.Type(typeName)
		if !ok || typ.Schema.Kind != schema.ObjectKind {
			return "", fmt.Errorf("field path %s: %s is not an object type", path, typeName)
		}
		var field schema.Field
		if i < len(parts) {
			found := false
			for _, f := range typ.Schema.Fields {
				if f.Name == parts[i] {
					field, found = f, true
				}
			}
			if !found {
				return "", fmt.Errorf("field path %s: no field %s in %s", path, parts[i], typeName)
			}
		} else if len(typ.Schema.Fields) == 1 {
			field = typ.Schema.Fields[0]
		} else {
			return "", fmt.Errorf("field path %s ends at multi-field type %s", path, typeName)
		}
		if field.Type != schema.Reference {
			return field.Type, nil
		}
		typeName = field.ReferencedType
	}
}

func keyValues(key []any, types []schema.FieldType) ([]any, error) {
	if len(key) != len(types) {
		return nil, fmt.Errorf("key has %d values, index has %d fields", len(key), len(types))
	}
	out := make([]any, len(key))
	for i, v := range key {
		converted, err := scalarValue(types[i], v)
		if err != nil {
			return nil, err
		}
		out[i] = converted
	}
	return out, nil
}

// keyText is the canonical text of a key tuple, identical across drivers.
func keyText(key []any) string {
	var b []byte
	b = append(b, '[')
	for i, v := range key {
		if i > 0 {
			b = append(b, ',')
		}
		if s, ok := v.(string); ok {
			b = appendQuoted(b, s)
		} else {
			b = fmt.Append(b, v)
		}
	}
	return string(append(b, ']'))
}
