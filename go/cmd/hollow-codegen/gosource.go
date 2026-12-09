package main

import (
	"fmt"
	"go/ast"
	"go/parser"
	"go/token"
	"reflect"
	"sort"
	"strconv"
	"strings"
	"unicode"

	"github.com/shadow-technologies/hollow-native/go/schema"
)

var basicFieldTypes = map[string]schema.FieldType{
	"int":     schema.Int,
	"int32":   schema.Int,
	"int64":   schema.Long,
	"bool":    schema.Boolean,
	"float32": schema.Float,
	"float64": schema.Double,
	"string":  schema.String,
}

func schemasFromGoSource(path, goTypesCSV string) ([]schema.Schema, error) {
	if strings.TrimSpace(path) == "" {
		return nil, fmt.Errorf("--go-source path is required")
	}
	fileSet := token.NewFileSet()
	parsed, err := parser.ParseFile(fileSet, path, nil, parser.ParseComments)
	if err != nil {
		return nil, err
	}

	structTypes := map[string]*ast.StructType{}
	for _, decl := range parsed.Decls {
		gen, ok := decl.(*ast.GenDecl)
		if !ok || gen.Tok != token.TYPE {
			continue
		}
		for _, spec := range gen.Specs {
			typeSpec, ok := spec.(*ast.TypeSpec)
			if !ok {
				continue
			}
			structType, ok := typeSpec.Type.(*ast.StructType)
			if !ok {
				continue
			}
			structTypes[typeSpec.Name.Name] = structType
		}
	}
	if len(structTypes) == 0 {
		return nil, fmt.Errorf("no struct type declarations found in %s", path)
	}

	typeNames := parseTypeNames(goTypesCSV)
	if len(typeNames) == 0 {
		typeNames = make([]string, 0, len(structTypes))
		for name := range structTypes {
			typeNames = append(typeNames, name)
		}
		sort.Strings(typeNames)
	}

	built := map[string]schema.Schema{}
	visiting := map[string]bool{}
	var order []string
	var visit func(string) error
	visit = func(typeName string) error {
		if _, ok := built[typeName]; ok {
			return nil
		}
		if visiting[typeName] {
			return fmt.Errorf("cyclic go-struct schema dependency at %s", typeName)
		}
		structType, ok := structTypes[typeName]
		if !ok {
			return fmt.Errorf("go type %s not found in %s", typeName, path)
		}
		visiting[typeName] = true
		fields, primaryKey, dependencies, err := inferObjectSchema(structType)
		if err != nil {
			return fmt.Errorf("infer schema for %s: %w", typeName, err)
		}
		for _, dep := range dependencies {
			if _, ok := structTypes[dep]; !ok {
				visiting[typeName] = false
				return fmt.Errorf("infer schema for %s: referenced type %s is not declared in %s (use explicit .hollow schemas for external/collection modeling)", typeName, dep, path)
			}
			if err := visit(dep); err != nil {
				visiting[typeName] = false
				return err
			}
		}
		s, err := schema.Object(typeName, fields, primaryKey...)
		if err != nil {
			visiting[typeName] = false
			return fmt.Errorf("build schema for %s: %w", typeName, err)
		}
		built[typeName] = s
		order = append(order, typeName)
		visiting[typeName] = false
		return nil
	}

	for _, name := range typeNames {
		if err := visit(name); err != nil {
			return nil, err
		}
	}

	schemas := make([]schema.Schema, 0, len(order))
	for _, name := range order {
		schemas = append(schemas, built[name])
	}
	return schemas, nil
}

func inferObjectSchema(structType *ast.StructType) ([]schema.Field, []string, []string, error) {
	fields := make([]schema.Field, 0, len(structType.Fields.List))
	primaryKey := make([]string, 0, 2)
	dependencies := make([]string, 0, 2)
	for _, field := range structType.Fields.List {
		if len(field.Names) == 0 {
			continue
		}
		for _, name := range field.Names {
			if name == nil || !ast.IsExported(name.Name) {
				continue
			}
			fieldName, isKey, skip, err := inferHollowFieldName(name.Name, field.Tag)
			if err != nil {
				return nil, nil, nil, err
			}
			if skip {
				continue
			}
			fieldType, referencedType, err := inferHollowFieldType(field.Type)
			if err != nil {
				return nil, nil, nil, fmt.Errorf("field %s: %w", name.Name, err)
			}
			schemaField := schema.Field{Name: fieldName, Type: fieldType}
			if referencedType != "" {
				schemaField.ReferencedType = referencedType
				dependencies = append(dependencies, referencedType)
			}
			fields = append(fields, schemaField)
			if isKey {
				primaryKey = append(primaryKey, fieldName)
			}
		}
	}
	return fields, primaryKey, dedupeStrings(dependencies), nil
}

func inferHollowFieldName(goFieldName string, rawTag *ast.BasicLit) (fieldName string, isKey bool, skip bool, err error) {
	fieldName = lowerFirst(goFieldName)
	if rawTag == nil {
		return fieldName, false, false, nil
	}
	unquotedTag, err := strconv.Unquote(rawTag.Value)
	if err != nil {
		return "", false, false, err
	}
	hollowTag := reflect.StructTag(unquotedTag).Get("hollow")
	if hollowTag == "" {
		return fieldName, false, false, nil
	}
	if hollowTag == "-" {
		return "", false, true, nil
	}
	parts := strings.Split(hollowTag, ",")
	if len(parts) > 0 && strings.TrimSpace(parts[0]) != "" {
		fieldName = strings.TrimSpace(parts[0])
	}
	for _, part := range parts[1:] {
		if strings.TrimSpace(part) == "key" {
			isKey = true
		}
	}
	return fieldName, isKey, false, nil
}

func inferHollowFieldType(expr ast.Expr) (schema.FieldType, string, error) {
	switch t := expr.(type) {
	case *ast.Ident:
		if fieldType, ok := basicFieldTypes[t.Name]; ok {
			return fieldType, "", nil
		}
		return schema.Reference, t.Name, nil
	case *ast.StarExpr:
		return inferReferenceTypeName(t.X)
	case *ast.SelectorExpr:
		return schema.Reference, t.Sel.Name, nil
	case *ast.ArrayType:
		if t.Len != nil {
			return "", "", fmt.Errorf("fixed-size arrays are unsupported")
		}
		if ident, ok := t.Elt.(*ast.Ident); ok && (ident.Name == "byte" || ident.Name == "uint8") {
			return schema.Bytes, "", nil
		}
		return "", "", fmt.Errorf("slice type is unsupported (only []byte maps to hollow bytes)")
	default:
		return "", "", fmt.Errorf("unsupported type expression %T", expr)
	}
}

func inferReferenceTypeName(expr ast.Expr) (schema.FieldType, string, error) {
	switch t := expr.(type) {
	case *ast.Ident:
		return schema.Reference, t.Name, nil
	case *ast.SelectorExpr:
		return schema.Reference, t.Sel.Name, nil
	default:
		return "", "", fmt.Errorf("unsupported pointer target %T", expr)
	}
}

func parseTypeNames(csv string) []string {
	csv = strings.TrimSpace(csv)
	if csv == "" {
		return nil
	}
	parts := strings.Split(csv, ",")
	names := make([]string, 0, len(parts))
	for _, part := range parts {
		name := strings.TrimSpace(part)
		if name != "" {
			names = append(names, name)
		}
	}
	return dedupeStrings(names)
}

func dedupeStrings(values []string) []string {
	if len(values) == 0 {
		return values
	}
	seen := map[string]struct{}{}
	result := make([]string, 0, len(values))
	for _, value := range values {
		if _, ok := seen[value]; ok {
			continue
		}
		seen[value] = struct{}{}
		result = append(result, value)
	}
	return result
}

func lowerFirst(value string) string {
	if value == "" {
		return value
	}
	runes := []rune(value)
	runes[0] = unicode.ToLower(runes[0])
	return string(runes)
}
