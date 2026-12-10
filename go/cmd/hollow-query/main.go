// SPDX-License-Identifier: Apache-2.0

package main

import (
	"fmt"
	"os"
	"sort"
	"strconv"
	"strings"

	"github.com/shadow-technologies/hollow-native/go/query"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

func main() {
	if len(os.Args) == 5 && !isSubcommand(os.Args[1]) {
		runFieldEquals(os.Args[1], os.Args[2], os.Args[3], os.Args[4])
		return
	}
	if len(os.Args) < 2 {
		printUsage()
		os.Exit(2)
	}
	switch os.Args[1] {
	case "field":
		if len(os.Args) != 6 {
			printUsage()
			os.Exit(2)
		}
		runFieldEquals(os.Args[2], os.Args[3], os.Args[4], os.Args[5])
	case "unique":
		if len(os.Args) != 6 {
			printUsage()
			os.Exit(2)
		}
		runUnique(os.Args[2], os.Args[3], os.Args[4], os.Args[5])
	case "primary":
		if len(os.Args) != 5 {
			printUsage()
			os.Exit(2)
		}
		runPrimaryKey(os.Args[2], os.Args[3], os.Args[4])
	case "match":
		if len(os.Args) != 5 {
			printUsage()
			os.Exit(2)
		}
		runFieldMatchAll(os.Args[2], os.Args[3], os.Args[4])
	case "match-type":
		if len(os.Args) != 6 {
			printUsage()
			os.Exit(2)
		}
		runFieldMatchType(os.Args[2], os.Args[3], os.Args[4], os.Args[5])
	case "hash":
		if len(os.Args) != 7 {
			printUsage()
			os.Exit(2)
		}
		runHash(os.Args[2], os.Args[3], os.Args[4], os.Args[5], os.Args[6])
	default:
		printUsage()
		os.Exit(2)
	}
}

func isSubcommand(v string) bool {
	switch v {
	case "field", "unique", "primary", "match", "match-type", "hash":
		return true
	default:
		return false
	}
}

func runFieldEquals(snapshotPath, typeName, fieldPath, value string) {
	engine, err := readSnapshot(snapshotPath)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	matches, err := query.FieldEquals(engine, typeName, fieldPath, value)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	for _, match := range matches {
		fmt.Printf("%s %d\n", match.Type, match.Ordinal)
	}
}

func runUnique(snapshotPath, typeName, keyPathsCSV, valuesCSV string) {
	engine, err := readSnapshot(snapshotPath)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	keyPaths := splitCSV(keyPathsCSV)
	values := splitCSV(valuesCSV)
	anyValues, err := coerceLookupValues(engine, typeName, keyPaths, values)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	match, ok, err := query.Unique(engine, typeName, keyPaths, anyValues...)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	if !ok {
		return
	}
	fmt.Printf("%s %d\n", match.Type, match.Ordinal)
}

func runPrimaryKey(snapshotPath, typeName, valuesCSV string) {
	engine, err := readSnapshot(snapshotPath)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	values := splitCSV(valuesCSV)
	typ, ok := engine.Type(typeName)
	if !ok || typ.Object == nil {
		fmt.Fprintf(os.Stderr, "object type %s not found\n", typeName)
		os.Exit(1)
	}
	anyValues, err := coerceLookupValues(engine, typeName, typ.Schema.PrimaryKey, values)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	match, ok, err := query.PrimaryKey(engine, typeName, anyValues...)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	if !ok {
		return
	}
	fmt.Printf("%s %d\n", match.Type, match.Ordinal)
}

func runFieldMatchAll(snapshotPath, fieldName, value string) {
	engine, err := readSnapshot(snapshotPath)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	matches, err := query.FieldMatchAll(engine, fieldName, value)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	printSortedMatches(matches)
}

func runFieldMatchType(snapshotPath, typeName, fieldName, value string) {
	engine, err := readSnapshot(snapshotPath)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	matches, err := query.FieldMatchByType(engine, typeName, fieldName, value)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	printSortedMatches(matches)
}

func runHash(snapshotPath, typeName, selectPath, queryPathsCSV, valuesCSV string) {
	engine, err := readSnapshot(snapshotPath)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	queryPaths := splitCSV(queryPathsCSV)
	values := splitCSV(valuesCSV)
	anyValues, err := coerceLookupValues(engine, typeName, queryPaths, values)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	matches, err := query.HashSelect(engine, typeName, selectPath, queryPaths, anyValues...)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	for _, match := range matches {
		fmt.Println(match)
	}
}

func readSnapshot(path string) (read.Engine, error) {
	f, err := os.Open(path)
	if err != nil {
		return read.Engine{}, err
	}
	defer f.Close()
	return read.ReadSnapshot(f)
}

func splitCSV(v string) []string {
	if v == "" {
		return nil
	}
	parts := strings.Split(v, ",")
	out := make([]string, 0, len(parts))
	for _, part := range parts {
		trimmed := strings.TrimSpace(part)
		if trimmed != "" {
			out = append(out, trimmed)
		}
	}
	return out
}

func coerceLookupValues(engine read.Engine, typeName string, keyPaths, values []string) ([]any, error) {
	if len(keyPaths) != len(values) {
		return nil, fmt.Errorf("key/value length mismatch: %d keys, %d values", len(keyPaths), len(values))
	}
	out := make([]any, len(values))
	for idx, value := range values {
		fieldType, ok := lookupFieldTypeForPath(engine, typeName, keyPaths[idx])
		if !ok {
			out[idx] = value
			continue
		}
		typed, err := parseLookupValue(fieldType, value)
		if err != nil {
			return nil, fmt.Errorf("invalid value %q for key path %q (%s): %w", value, keyPaths[idx], fieldType, err)
		}
		out[idx] = typed
	}
	return out, nil
}

func lookupFieldTypeForPath(engine read.Engine, rootTypeName, path string) (schema.FieldType, bool) {
	typ, ok := engine.Type(rootTypeName)
	if !ok || typ.Object == nil {
		return "", false
	}
	parts := splitPath(path)
	if len(parts) == 0 {
		return "", false
	}
	current := typ.Schema
	for idx, part := range parts {
		field, ok := schemaFieldByName(current, part)
		if !ok {
			return "", false
		}
		if idx == len(parts)-1 {
			return field.Type, true
		}
		if field.Type != schema.Reference {
			return "", false
		}
		next, ok := engine.Type(field.ReferencedType)
		if !ok || next.Object == nil {
			return "", false
		}
		current = next.Schema
	}
	return "", false
}

func splitPath(path string) []string {
	rawParts := strings.Split(path, ".")
	out := make([]string, 0, len(rawParts))
	for _, raw := range rawParts {
		trimmed := strings.TrimSpace(raw)
		if trimmed != "" {
			out = append(out, trimmed)
		}
	}
	return out
}

func schemaFieldByName(s schema.Schema, name string) (schema.Field, bool) {
	for _, field := range s.Fields {
		if field.Name == name {
			return field, true
		}
	}
	return schema.Field{}, false
}

func parseLookupValue(fieldType schema.FieldType, raw string) (any, error) {
	switch fieldType {
	case schema.Int:
		value, err := strconv.ParseInt(raw, 10, 32)
		if err != nil {
			return nil, err
		}
		return int32(value), nil
	case schema.Long:
		value, err := strconv.ParseInt(raw, 10, 64)
		if err != nil {
			return nil, err
		}
		return value, nil
	case schema.Reference:
		value, err := strconv.ParseInt(raw, 10, 32)
		if err != nil {
			return nil, err
		}
		return int32(value), nil
	case schema.Boolean:
		value, err := strconv.ParseBool(raw)
		if err != nil {
			return nil, err
		}
		return value, nil
	case schema.Float:
		value, err := strconv.ParseFloat(raw, 32)
		if err != nil {
			return nil, err
		}
		return float32(value), nil
	case schema.Double:
		value, err := strconv.ParseFloat(raw, 64)
		if err != nil {
			return nil, err
		}
		return value, nil
	case schema.Bytes:
		return []byte(raw), nil
	case schema.String:
		return raw, nil
	default:
		return raw, nil
	}
}

func printSortedMatches(matches []query.Match) {
	sort.Slice(matches, func(i, j int) bool {
		if matches[i].Type == matches[j].Type {
			return matches[i].Ordinal < matches[j].Ordinal
		}
		return matches[i].Type < matches[j].Type
	})
	for _, match := range matches {
		fmt.Printf("%s %d\n", match.Type, match.Ordinal)
	}
}

func printUsage() {
	fmt.Fprintln(os.Stderr, "usage:")
	fmt.Fprintln(os.Stderr, "  hollow-query <snapshot> <type> <field-path> <value>")
	fmt.Fprintln(os.Stderr, "  hollow-query field <snapshot> <type> <field-path> <value>")
	fmt.Fprintln(os.Stderr, "  hollow-query unique <snapshot> <type> <key-paths-csv> <values-csv>")
	fmt.Fprintln(os.Stderr, "  hollow-query primary <snapshot> <type> <primary-key-values-csv>")
	fmt.Fprintln(os.Stderr, "  hollow-query match <snapshot> <field-name> <value>")
	fmt.Fprintln(os.Stderr, "  hollow-query match-type <snapshot> <type> <field-name> <value>")
	fmt.Fprintln(os.Stderr, "  hollow-query hash <snapshot> <type> <select-path> <query-paths-csv> <values-csv>")
}
