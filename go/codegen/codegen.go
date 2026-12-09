package codegen

import (
	"bytes"
	"fmt"
	"go/format"
	"strings"
	"unicode"

	"github.com/shadow-technologies/hollow-native/go/schema"
)

type GenerateOptions struct {
	APIName         string
	GetterPrefix    string
	BooleanIsPrefix bool
}

func GenerateObjectAccessor(pkg string, s schema.Schema) ([]byte, error) {
	if s.Kind != schema.ObjectKind {
		return nil, fmt.Errorf("object accessor generation requires object schema")
	}
	var b bytes.Buffer
	fmt.Fprintf(&b, "package %s\n\n", pkg)
	writeImports(&b, false)
	ctx := generationContext{
		typeKinds:       map[string]schema.Kind{},
		schemas:         map[string]schema.Schema{},
		typedReferences: false,
	}
	writeObjectAccessor(&b, s, ctx)
	out, err := format.Source(b.Bytes())
	if err != nil {
		return nil, err
	}
	return out, nil
}

func GenerateAccessors(pkg string, schemas []schema.Schema) ([]byte, error) {
	return GenerateAccessorsWithOptions(pkg, schemas, GenerateOptions{})
}

func GenerateAccessorsWithOptions(pkg string, schemas []schema.Schema, opts GenerateOptions) ([]byte, error) {
	opts = opts.withDefaults()
	var b bytes.Buffer
	fmt.Fprintf(&b, "package %s\n\n", pkg)
	writeImports(&b, hasObjectSchema(schemas))
	ctx := generationContext{
		typeKinds:       schemaTypeKinds(schemas),
		schemas:         schemaByName(schemas),
		typedReferences: true,
		getterPrefix:    opts.GetterPrefix,
		booleanIsPrefix: opts.BooleanIsPrefix,
	}
	for _, s := range schemas {
		switch s.Kind {
		case schema.ObjectKind:
			writeObjectAccessor(&b, s, ctx)
		case schema.ListKind:
			writeListAccessor(&b, s, ctx)
		case schema.SetKind:
			writeSetAccessor(&b, s, ctx)
		case schema.MapKind:
			writeMapAccessor(&b, s, ctx)
		default:
			return nil, fmt.Errorf("unsupported schema kind %s", s.Kind)
		}
	}
	writeAPIFacade(&b, opts.APIName, schemas, ctx)
	out, err := format.Source(b.Bytes())
	if err != nil {
		return nil, err
	}
	return out, nil
}

type generationContext struct {
	typeKinds       map[string]schema.Kind
	schemas         map[string]schema.Schema
	typedReferences bool
	getterPrefix    string
	booleanIsPrefix bool
}

func (ctx generationContext) hasType(name string) bool {
	_, ok := ctx.typeKinds[name]
	return ok
}

func (ctx generationContext) getterName(field schema.Field) string {
	name := exportName(field.Name)
	if ctx.getterPrefix == "" {
		if ctx.booleanIsPrefix && field.Type == schema.Boolean {
			return "Is" + name
		}
		return name
	}
	return ctx.getterPrefix + name
}

func (opts GenerateOptions) withDefaults() GenerateOptions {
	if strings.TrimSpace(opts.APIName) == "" {
		opts.APIName = "HollowAPI"
	}
	opts.APIName = exportName(opts.APIName)
	if strings.TrimSpace(opts.GetterPrefix) != "" {
		opts.GetterPrefix = exportName(opts.GetterPrefix)
	} else {
		opts.GetterPrefix = ""
	}
	return opts
}

func schemaTypeKinds(schemas []schema.Schema) map[string]schema.Kind {
	out := make(map[string]schema.Kind, len(schemas))
	for _, s := range schemas {
		out[s.Name] = s.Kind
	}
	return out
}

func schemaByName(schemas []schema.Schema) map[string]schema.Schema {
	out := make(map[string]schema.Schema, len(schemas))
	for _, s := range schemas {
		out[s.Name] = s
	}
	return out
}

func hasObjectSchema(schemas []schema.Schema) bool {
	for _, s := range schemas {
		if s.Kind == schema.ObjectKind {
			return true
		}
	}
	return false
}

func writeImports(b *bytes.Buffer, includeIndex bool) {
	if !includeIndex {
		b.WriteString("import \"github.com/shadow-technologies/hollow-native/go/read\"\n\n")
		return
	}
	b.WriteString("import (\n")
	b.WriteString("\t\"github.com/shadow-technologies/hollow-native/go/index\"\n")
	b.WriteString("\t\"github.com/shadow-technologies/hollow-native/go/read\"\n")
	b.WriteString(")\n\n")
}

func writeObjectAccessor(b *bytes.Buffer, s schema.Schema, ctx generationContext) {
	typeName := exportName(s.Name)
	fmt.Fprintf(b, "type %s struct {\n\tengine read.Engine\n\tstate *read.ObjectState\n\tordinal int32\n}\n\n", typeName)
	fmt.Fprintf(b, "func New%s(engine read.Engine, ordinal int32) (%s, bool) {\n", typeName, typeName)
	fmt.Fprintf(b, "\ttyp, ok := engine.Type(%q)\n", s.Name)
	fmt.Fprintf(b, "\tif !ok || typ.Object == nil { return %s{}, false }\n", typeName)
	fmt.Fprintf(b, "\treturn %s{engine: engine, state: typ.Object, ordinal: ordinal}, true\n}\n\n", typeName)
	fmt.Fprintf(b, "func (r %s) Ordinal() int32 { return r.ordinal }\n\n", typeName)
	fmt.Fprintf(b, "func (r %s) Valid() bool { return r.state != nil }\n\n", typeName)
	for _, field := range s.Fields {
		method := ctx.getterName(field)
		switch field.Type {
		case schema.Int:
			fmt.Fprintf(b, "func (r %s) %s() (int32, bool) { return r.state.ReadInt(r.ordinal, %q) }\n\n", typeName, method, field.Name)
		case schema.Long:
			fmt.Fprintf(b, "func (r %s) %s() (int64, bool) { return r.state.ReadLong(r.ordinal, %q) }\n\n", typeName, method, field.Name)
		case schema.Boolean:
			fmt.Fprintf(b, "func (r %s) %s() (bool, bool) { return r.state.ReadBool(r.ordinal, %q) }\n\n", typeName, method, field.Name)
		case schema.Float:
			fmt.Fprintf(b, "func (r %s) %s() (float32, bool) { return r.state.ReadFloat(r.ordinal, %q) }\n\n", typeName, method, field.Name)
		case schema.Double:
			fmt.Fprintf(b, "func (r %s) %s() (float64, bool) { return r.state.ReadDouble(r.ordinal, %q) }\n\n", typeName, method, field.Name)
		case schema.String:
			fmt.Fprintf(b, "func (r %s) %s() (string, bool) { return r.state.ReadString(r.ordinal, %q) }\n\n", typeName, method, field.Name)
			fmt.Fprintf(b, "func (r %s) Is%sEqual(value string) bool {\n", typeName, method)
			fmt.Fprintf(b, "\tgot, ok := r.%s()\n", method)
			fmt.Fprintf(b, "\treturn ok && got == value\n}\n\n")
		case schema.Bytes:
			fmt.Fprintf(b, "func (r %s) %s() ([]byte, bool) { return r.state.ReadBytes(r.ordinal, %q) }\n\n", typeName, method, field.Name)
		case schema.Reference:
			fmt.Fprintf(b, "func (r %s) %sOrdinal() (int32, bool) { return r.state.ReadOrdinal(r.ordinal, %q) }\n\n", typeName, method, field.Name)
			if ctx.typedReferences && ctx.hasType(field.ReferencedType) {
				referenceType := exportName(field.ReferencedType)
				fmt.Fprintf(b, "func (r %s) %s() (%s, bool) {\n", typeName, method, referenceType)
				fmt.Fprintf(b, "\tordinal, ok := r.state.ReadOrdinal(r.ordinal, %q)\n", field.Name)
				fmt.Fprintf(b, "\tif !ok { return %s{}, false }\n", referenceType)
				fmt.Fprintf(b, "\treturn New%s(r.engine, ordinal)\n}\n\n", referenceType)
			}
		}
	}
	for _, shortcut := range ctx.referenceShortcutsForObject(s) {
		method := ctx.getterName(shortcut.SourceField) + "As" + shortcutTypeSuffix(shortcut.LeafType)
		writeObjectShortcutAccessor(b, typeName, method, shortcut)
		if shortcut.LeafType == schema.String {
			fmt.Fprintf(b, "func (r %s) Is%sEqual(value string) bool {\n", typeName, method)
			fmt.Fprintf(b, "\tgot, ok := r.%s()\n", method)
			fmt.Fprintf(b, "\treturn ok && got == value\n}\n\n")
		}
	}
}

func writeListAccessor(b *bytes.Buffer, s schema.Schema, ctx generationContext) {
	typeName := exportName(s.Name)
	fmt.Fprintf(b, "type %s struct {\n\tengine read.Engine\n\tstate *read.ListState\n\tordinal int32\n}\n\n", typeName)
	fmt.Fprintf(b, "func New%s(engine read.Engine, ordinal int32) (%s, bool) {\n", typeName, typeName)
	fmt.Fprintf(b, "\ttyp, ok := engine.Type(%q)\n", s.Name)
	fmt.Fprintf(b, "\tif !ok || typ.List == nil { return %s{}, false }\n", typeName)
	fmt.Fprintf(b, "\treturn %s{engine: engine, state: typ.List, ordinal: ordinal}, true\n}\n\n", typeName)
	fmt.Fprintf(b, "func (r %s) Ordinal() int32 { return r.ordinal }\n\n", typeName)
	fmt.Fprintf(b, "func (r %s) Valid() bool { return r.state != nil }\n\n", typeName)
	fmt.Fprintf(b, "func (r %s) ElementOrdinals() []int32 { return r.state.Elements(r.ordinal) }\n\n", typeName)
	fmt.Fprintf(b, "func (r %s) Len() int { return len(r.state.Elements(r.ordinal)) }\n\n", typeName)
	if ctx.typedReferences && ctx.hasType(s.Element) {
		elementType := exportName(s.Element)
		fmt.Fprintf(b, "func (r %s) Element(index int) (%s, bool) {\n", typeName, elementType)
		fmt.Fprintf(b, "\tordinals := r.state.Elements(r.ordinal)\n")
		fmt.Fprintf(b, "\tif index < 0 || index >= len(ordinals) { return %s{}, false }\n", elementType)
		fmt.Fprintf(b, "\treturn New%s(r.engine, ordinals[index])\n}\n\n", elementType)
		fmt.Fprintf(b, "func (r %s) Elements() []%s {\n", typeName, elementType)
		fmt.Fprintf(b, "\tordinals := r.state.Elements(r.ordinal)\n")
		fmt.Fprintf(b, "\tout := make([]%s, 0, len(ordinals))\n", elementType)
		fmt.Fprintf(b, "\tfor _, ordinal := range ordinals {\n")
		fmt.Fprintf(b, "\t\tvalue, ok := New%s(r.engine, ordinal)\n", elementType)
		fmt.Fprintf(b, "\t\tif ok { out = append(out, value) }\n")
		fmt.Fprintf(b, "\t}\n")
		fmt.Fprintf(b, "\treturn out\n}\n\n")
	}
}

func writeSetAccessor(b *bytes.Buffer, s schema.Schema, ctx generationContext) {
	typeName := exportName(s.Name)
	fmt.Fprintf(b, "type %s struct {\n\tengine read.Engine\n\tstate *read.SetState\n\tordinal int32\n}\n\n", typeName)
	fmt.Fprintf(b, "func New%s(engine read.Engine, ordinal int32) (%s, bool) {\n", typeName, typeName)
	fmt.Fprintf(b, "\ttyp, ok := engine.Type(%q)\n", s.Name)
	fmt.Fprintf(b, "\tif !ok || typ.Set == nil { return %s{}, false }\n", typeName)
	fmt.Fprintf(b, "\treturn %s{engine: engine, state: typ.Set, ordinal: ordinal}, true\n}\n\n", typeName)
	fmt.Fprintf(b, "func (r %s) Ordinal() int32 { return r.ordinal }\n\n", typeName)
	fmt.Fprintf(b, "func (r %s) Valid() bool { return r.state != nil }\n\n", typeName)
	fmt.Fprintf(b, "func (r %s) ElementOrdinals() []int32 { return r.state.Elements(r.ordinal) }\n\n", typeName)
	fmt.Fprintf(b, "func (r %s) Len() int { return len(r.state.Elements(r.ordinal)) }\n\n", typeName)
	if ctx.typedReferences && ctx.hasType(s.Element) {
		elementType := exportName(s.Element)
		fmt.Fprintf(b, "func (r %s) Elements() []%s {\n", typeName, elementType)
		fmt.Fprintf(b, "\tordinals := r.state.Elements(r.ordinal)\n")
		fmt.Fprintf(b, "\tout := make([]%s, 0, len(ordinals))\n", elementType)
		fmt.Fprintf(b, "\tfor _, ordinal := range ordinals {\n")
		fmt.Fprintf(b, "\t\tvalue, ok := New%s(r.engine, ordinal)\n", elementType)
		fmt.Fprintf(b, "\t\tif ok { out = append(out, value) }\n")
		fmt.Fprintf(b, "\t}\n")
		fmt.Fprintf(b, "\treturn out\n}\n\n")
	}
}

func writeMapAccessor(b *bytes.Buffer, s schema.Schema, ctx generationContext) {
	typeName := exportName(s.Name)
	entryType := typeName + "Entry"
	fmt.Fprintf(b, "type %s struct {\n\tengine read.Engine\n\tkeyOrdinal int32\n\tvalueOrdinal int32\n}\n\n", entryType)
	fmt.Fprintf(b, "func (e %s) KeyOrdinal() int32 { return e.keyOrdinal }\n\n", entryType)
	fmt.Fprintf(b, "func (e %s) ValueOrdinal() int32 { return e.valueOrdinal }\n\n", entryType)
	if ctx.typedReferences && ctx.hasType(s.Key) {
		keyType := exportName(s.Key)
		fmt.Fprintf(b, "func (e %s) Key() (%s, bool) { return New%s(e.engine, e.keyOrdinal) }\n\n", entryType, keyType, keyType)
	}
	if ctx.typedReferences && ctx.hasType(s.Value) {
		valueType := exportName(s.Value)
		fmt.Fprintf(b, "func (e %s) Value() (%s, bool) { return New%s(e.engine, e.valueOrdinal) }\n\n", entryType, valueType, valueType)
	}
	fmt.Fprintf(b, "type %s struct {\n\tengine read.Engine\n\tstate *read.MapState\n\tordinal int32\n}\n\n", typeName)
	fmt.Fprintf(b, "func New%s(engine read.Engine, ordinal int32) (%s, bool) {\n", typeName, typeName)
	fmt.Fprintf(b, "\ttyp, ok := engine.Type(%q)\n", s.Name)
	fmt.Fprintf(b, "\tif !ok || typ.Map == nil { return %s{}, false }\n", typeName)
	fmt.Fprintf(b, "\treturn %s{engine: engine, state: typ.Map, ordinal: ordinal}, true\n}\n\n", typeName)
	fmt.Fprintf(b, "func (r %s) Ordinal() int32 { return r.ordinal }\n\n", typeName)
	fmt.Fprintf(b, "func (r %s) Valid() bool { return r.state != nil }\n\n", typeName)
	fmt.Fprintf(b, "func (r %s) Entries() []read.MapEntry { return r.state.Entries(r.ordinal) }\n\n", typeName)
	fmt.Fprintf(b, "func (r %s) Len() int { return len(r.state.Entries(r.ordinal)) }\n\n", typeName)
	fmt.Fprintf(b, "func (r %s) TypedEntries() []%s {\n", typeName, entryType)
	fmt.Fprintf(b, "\tentries := r.state.Entries(r.ordinal)\n")
	fmt.Fprintf(b, "\tout := make([]%s, 0, len(entries))\n", entryType)
	fmt.Fprintf(b, "\tfor _, entry := range entries {\n")
	fmt.Fprintf(b, "\t\tout = append(out, %s{engine: r.engine, keyOrdinal: entry.KeyOrdinal, valueOrdinal: entry.ValueOrdinal})\n", entryType)
	fmt.Fprintf(b, "\t}\n")
	fmt.Fprintf(b, "\treturn out\n}\n\n")
}

func writeAPIFacade(b *bytes.Buffer, apiName string, schemas []schema.Schema, ctx generationContext) {
	writeTypeNameConstants(b, schemas)
	fmt.Fprintf(b, "type %s struct {\n\tengine read.Engine\n}\n\n", apiName)
	fmt.Fprintf(b, "func New%s(engine read.Engine) %s {\n", apiName, apiName)
	fmt.Fprintf(b, "\treturn %s{engine: engine}\n}\n\n", apiName)
	fmt.Fprintf(b, "func (a %s) Engine() read.Engine { return a.engine }\n\n", apiName)
	for _, s := range schemas {
		typeName := exportName(s.Name)
		fmt.Fprintf(b, "func (a %s) %s(ordinal int32) (%s, bool) { return New%s(a.engine, ordinal) }\n\n", apiName, typeName, typeName, typeName)
		writeTypeAPI(b, apiName, s, ctx)
		writeTypeRecordHelpers(b, apiName, s)
		if s.Kind == schema.ObjectKind {
			writeObjectDataAccessor(b, apiName, s, ctx)
			writeObjectIndexHelpers(b, apiName, s)
		}
		if s.Kind == schema.ObjectKind && len(s.PrimaryKey) > 0 {
			writePrimaryKeyHelpers(b, apiName, s, ctx)
		}
	}
}

func writeTypeAPI(b *bytes.Buffer, apiName string, s schema.Schema, ctx generationContext) {
	typeName := exportName(s.Name)
	typeAPIName := typeName + "TypeAPI"
	switch s.Kind {
	case schema.ObjectKind:
		fmt.Fprintf(b, "type %s struct {\n\tengine read.Engine\n\tstate *read.ObjectState\n}\n\n", typeAPIName)
		fmt.Fprintf(b, "func New%s(engine read.Engine) (%s, bool) {\n", typeAPIName, typeAPIName)
		fmt.Fprintf(b, "\ttyp, ok := engine.Type(%q)\n", s.Name)
		fmt.Fprintf(b, "\tif !ok || typ.Object == nil { return %s{}, false }\n", typeAPIName)
		fmt.Fprintf(b, "\treturn %s{engine: engine, state: typ.Object}, true\n}\n\n", typeAPIName)
		fmt.Fprintf(b, "func (a %s) %s() (%s, bool) { return New%s(a.engine) }\n\n", apiName, typeAPIName, typeAPIName, typeAPIName)
		fmt.Fprintf(b, "func (t %s) Get(ordinal int32) (%s, bool) { return New%s(t.engine, ordinal) }\n\n", typeAPIName, typeName, typeName)
		fmt.Fprintf(b, "func (t %s) Ordinals() []int32 {\n", typeAPIName)
		fmt.Fprintf(b, "\tif t.state == nil || t.state.MaxOrdinal < 0 { return nil }\n")
		fmt.Fprintf(b, "\tordinals := make([]int32, 0, int(t.state.MaxOrdinal)+1)\n")
		fmt.Fprintf(b, "\tfor ordinal := int32(0); ordinal <= t.state.MaxOrdinal; ordinal++ {\n")
		fmt.Fprintf(b, "\t\tif t.state.IsPopulated(ordinal) { ordinals = append(ordinals, ordinal) }\n")
		fmt.Fprintf(b, "\t}\n")
		fmt.Fprintf(b, "\treturn ordinals\n}\n\n")
		fmt.Fprintf(b, "func (t %s) Records() []%s {\n", typeAPIName, typeName)
		fmt.Fprintf(b, "\tordinals := t.Ordinals()\n")
		fmt.Fprintf(b, "\tout := make([]%s, 0, len(ordinals))\n", typeName)
		fmt.Fprintf(b, "\tfor _, ordinal := range ordinals {\n")
		fmt.Fprintf(b, "\t\tvalue, ok := New%s(t.engine, ordinal)\n", typeName)
		fmt.Fprintf(b, "\t\tif ok { out = append(out, value) }\n")
		fmt.Fprintf(b, "\t}\n")
		fmt.Fprintf(b, "\treturn out\n}\n\n")
		fmt.Fprintf(b, "func (t %s) ForEach(fn func(%s) bool) {\n", typeAPIName, typeName)
		fmt.Fprintf(b, "\tfor _, ordinal := range t.Ordinals() {\n")
		fmt.Fprintf(b, "\t\tvalue, ok := New%s(t.engine, ordinal)\n", typeName)
		fmt.Fprintf(b, "\t\tif !ok { continue }\n")
		fmt.Fprintf(b, "\t\tif !fn(value) { return }\n")
		fmt.Fprintf(b, "\t}\n")
		fmt.Fprintf(b, "}\n\n")
		for _, field := range s.Fields {
			method := ctx.getterName(field)
			switch field.Type {
			case schema.Int:
				fmt.Fprintf(b, "func (t %s) %s(ordinal int32) (int32, bool) { return t.state.ReadInt(ordinal, %q) }\n\n", typeAPIName, method, field.Name)
			case schema.Long:
				fmt.Fprintf(b, "func (t %s) %s(ordinal int32) (int64, bool) { return t.state.ReadLong(ordinal, %q) }\n\n", typeAPIName, method, field.Name)
			case schema.Boolean:
				fmt.Fprintf(b, "func (t %s) %s(ordinal int32) (bool, bool) { return t.state.ReadBool(ordinal, %q) }\n\n", typeAPIName, method, field.Name)
			case schema.Float:
				fmt.Fprintf(b, "func (t %s) %s(ordinal int32) (float32, bool) { return t.state.ReadFloat(ordinal, %q) }\n\n", typeAPIName, method, field.Name)
			case schema.Double:
				fmt.Fprintf(b, "func (t %s) %s(ordinal int32) (float64, bool) { return t.state.ReadDouble(ordinal, %q) }\n\n", typeAPIName, method, field.Name)
			case schema.String:
				fmt.Fprintf(b, "func (t %s) %s(ordinal int32) (string, bool) { return t.state.ReadString(ordinal, %q) }\n\n", typeAPIName, method, field.Name)
				fmt.Fprintf(b, "func (t %s) Is%sEqual(ordinal int32, value string) bool {\n", typeAPIName, method)
				fmt.Fprintf(b, "\tgot, ok := t.%s(ordinal)\n", method)
				fmt.Fprintf(b, "\treturn ok && got == value\n}\n\n")
			case schema.Bytes:
				fmt.Fprintf(b, "func (t %s) %s(ordinal int32) ([]byte, bool) { return t.state.ReadBytes(ordinal, %q) }\n\n", typeAPIName, method, field.Name)
			case schema.Reference:
				fmt.Fprintf(b, "func (t %s) %sOrdinal(ordinal int32) (int32, bool) { return t.state.ReadOrdinal(ordinal, %q) }\n\n", typeAPIName, method, field.Name)
				if ctx.typedReferences && ctx.hasType(field.ReferencedType) {
					referenceType := exportName(field.ReferencedType)
					fmt.Fprintf(b, "func (t %s) %s(ordinal int32) (%s, bool) {\n", typeAPIName, method, referenceType)
					fmt.Fprintf(b, "\trefOrdinal, ok := t.state.ReadOrdinal(ordinal, %q)\n", field.Name)
					fmt.Fprintf(b, "\tif !ok { return %s{}, false }\n", referenceType)
					fmt.Fprintf(b, "\treturn New%s(t.engine, refOrdinal)\n}\n\n", referenceType)
				}
			}
		}
		for _, shortcut := range ctx.referenceShortcutsForObject(s) {
			method := ctx.getterName(shortcut.SourceField) + "As" + shortcutTypeSuffix(shortcut.LeafType)
			writeTypeAPIShortcutAccessor(b, typeAPIName, method, shortcut)
			if shortcut.LeafType == schema.String {
				fmt.Fprintf(b, "func (t %s) Is%sEqual(ordinal int32, value string) bool {\n", typeAPIName, method)
				fmt.Fprintf(b, "\tgot, ok := t.%s(ordinal)\n", method)
				fmt.Fprintf(b, "\treturn ok && got == value\n}\n\n")
			}
		}
	case schema.ListKind:
		fmt.Fprintf(b, "type %s struct {\n\tengine read.Engine\n\tstate *read.ListState\n}\n\n", typeAPIName)
		fmt.Fprintf(b, "func New%s(engine read.Engine) (%s, bool) {\n", typeAPIName, typeAPIName)
		fmt.Fprintf(b, "\ttyp, ok := engine.Type(%q)\n", s.Name)
		fmt.Fprintf(b, "\tif !ok || typ.List == nil { return %s{}, false }\n", typeAPIName)
		fmt.Fprintf(b, "\treturn %s{engine: engine, state: typ.List}, true\n}\n\n", typeAPIName)
		fmt.Fprintf(b, "func (a %s) %s() (%s, bool) { return New%s(a.engine) }\n\n", apiName, typeAPIName, typeAPIName, typeAPIName)
		fmt.Fprintf(b, "func (t %s) Get(ordinal int32) (%s, bool) { return New%s(t.engine, ordinal) }\n\n", typeAPIName, typeName, typeName)
		fmt.Fprintf(b, "func (t %s) Ordinals() []int32 {\n", typeAPIName)
		fmt.Fprintf(b, "\tif t.state == nil || t.state.MaxOrdinal < 0 { return nil }\n")
		fmt.Fprintf(b, "\tordinals := make([]int32, 0, int(t.state.MaxOrdinal)+1)\n")
		fmt.Fprintf(b, "\tfor ordinal := int32(0); ordinal <= t.state.MaxOrdinal; ordinal++ {\n")
		fmt.Fprintf(b, "\t\tif t.state.IsPopulated(ordinal) { ordinals = append(ordinals, ordinal) }\n")
		fmt.Fprintf(b, "\t}\n")
		fmt.Fprintf(b, "\treturn ordinals\n}\n\n")
		fmt.Fprintf(b, "func (t %s) Records() []%s {\n", typeAPIName, typeName)
		fmt.Fprintf(b, "\tordinals := t.Ordinals()\n")
		fmt.Fprintf(b, "\tout := make([]%s, 0, len(ordinals))\n", typeName)
		fmt.Fprintf(b, "\tfor _, ordinal := range ordinals {\n")
		fmt.Fprintf(b, "\t\tvalue, ok := New%s(t.engine, ordinal)\n", typeName)
		fmt.Fprintf(b, "\t\tif ok { out = append(out, value) }\n")
		fmt.Fprintf(b, "\t}\n")
		fmt.Fprintf(b, "\treturn out\n}\n\n")
		fmt.Fprintf(b, "func (t %s) ForEach(fn func(%s) bool) {\n", typeAPIName, typeName)
		fmt.Fprintf(b, "\tfor _, ordinal := range t.Ordinals() {\n")
		fmt.Fprintf(b, "\t\tvalue, ok := New%s(t.engine, ordinal)\n", typeName)
		fmt.Fprintf(b, "\t\tif !ok { continue }\n")
		fmt.Fprintf(b, "\t\tif !fn(value) { return }\n")
		fmt.Fprintf(b, "\t}\n")
		fmt.Fprintf(b, "}\n\n")
		fmt.Fprintf(b, "func (t %s) ElementOrdinals(ordinal int32) []int32 { return t.state.Elements(ordinal) }\n\n", typeAPIName)
		fmt.Fprintf(b, "func (t %s) Len(ordinal int32) int { return len(t.state.Elements(ordinal)) }\n\n", typeAPIName)
		if ctx.typedReferences && ctx.hasType(s.Element) {
			elementType := exportName(s.Element)
			fmt.Fprintf(b, "func (t %s) Element(ordinal int32, index int) (%s, bool) {\n", typeAPIName, elementType)
			fmt.Fprintf(b, "\tordinals := t.state.Elements(ordinal)\n")
			fmt.Fprintf(b, "\tif index < 0 || index >= len(ordinals) { return %s{}, false }\n", elementType)
			fmt.Fprintf(b, "\treturn New%s(t.engine, ordinals[index])\n}\n\n", elementType)
			fmt.Fprintf(b, "func (t %s) Elements(ordinal int32) []%s {\n", typeAPIName, elementType)
			fmt.Fprintf(b, "\tordinals := t.state.Elements(ordinal)\n")
			fmt.Fprintf(b, "\tout := make([]%s, 0, len(ordinals))\n", elementType)
			fmt.Fprintf(b, "\tfor _, refOrdinal := range ordinals {\n")
			fmt.Fprintf(b, "\t\tvalue, ok := New%s(t.engine, refOrdinal)\n", elementType)
			fmt.Fprintf(b, "\t\tif ok { out = append(out, value) }\n")
			fmt.Fprintf(b, "\t}\n")
			fmt.Fprintf(b, "\treturn out\n}\n\n")
		}
	case schema.SetKind:
		fmt.Fprintf(b, "type %s struct {\n\tengine read.Engine\n\tstate *read.SetState\n}\n\n", typeAPIName)
		fmt.Fprintf(b, "func New%s(engine read.Engine) (%s, bool) {\n", typeAPIName, typeAPIName)
		fmt.Fprintf(b, "\ttyp, ok := engine.Type(%q)\n", s.Name)
		fmt.Fprintf(b, "\tif !ok || typ.Set == nil { return %s{}, false }\n", typeAPIName)
		fmt.Fprintf(b, "\treturn %s{engine: engine, state: typ.Set}, true\n}\n\n", typeAPIName)
		fmt.Fprintf(b, "func (a %s) %s() (%s, bool) { return New%s(a.engine) }\n\n", apiName, typeAPIName, typeAPIName, typeAPIName)
		fmt.Fprintf(b, "func (t %s) Get(ordinal int32) (%s, bool) { return New%s(t.engine, ordinal) }\n\n", typeAPIName, typeName, typeName)
		fmt.Fprintf(b, "func (t %s) Ordinals() []int32 {\n", typeAPIName)
		fmt.Fprintf(b, "\tif t.state == nil || t.state.MaxOrdinal < 0 { return nil }\n")
		fmt.Fprintf(b, "\tordinals := make([]int32, 0, int(t.state.MaxOrdinal)+1)\n")
		fmt.Fprintf(b, "\tfor ordinal := int32(0); ordinal <= t.state.MaxOrdinal; ordinal++ {\n")
		fmt.Fprintf(b, "\t\tif t.state.IsPopulated(ordinal) { ordinals = append(ordinals, ordinal) }\n")
		fmt.Fprintf(b, "\t}\n")
		fmt.Fprintf(b, "\treturn ordinals\n}\n\n")
		fmt.Fprintf(b, "func (t %s) Records() []%s {\n", typeAPIName, typeName)
		fmt.Fprintf(b, "\tordinals := t.Ordinals()\n")
		fmt.Fprintf(b, "\tout := make([]%s, 0, len(ordinals))\n", typeName)
		fmt.Fprintf(b, "\tfor _, ordinal := range ordinals {\n")
		fmt.Fprintf(b, "\t\tvalue, ok := New%s(t.engine, ordinal)\n", typeName)
		fmt.Fprintf(b, "\t\tif ok { out = append(out, value) }\n")
		fmt.Fprintf(b, "\t}\n")
		fmt.Fprintf(b, "\treturn out\n}\n\n")
		fmt.Fprintf(b, "func (t %s) ForEach(fn func(%s) bool) {\n", typeAPIName, typeName)
		fmt.Fprintf(b, "\tfor _, ordinal := range t.Ordinals() {\n")
		fmt.Fprintf(b, "\t\tvalue, ok := New%s(t.engine, ordinal)\n", typeName)
		fmt.Fprintf(b, "\t\tif !ok { continue }\n")
		fmt.Fprintf(b, "\t\tif !fn(value) { return }\n")
		fmt.Fprintf(b, "\t}\n")
		fmt.Fprintf(b, "}\n\n")
		fmt.Fprintf(b, "func (t %s) ElementOrdinals(ordinal int32) []int32 { return t.state.Elements(ordinal) }\n\n", typeAPIName)
		fmt.Fprintf(b, "func (t %s) Len(ordinal int32) int { return len(t.state.Elements(ordinal)) }\n\n", typeAPIName)
		if ctx.typedReferences && ctx.hasType(s.Element) {
			elementType := exportName(s.Element)
			fmt.Fprintf(b, "func (t %s) Elements(ordinal int32) []%s {\n", typeAPIName, elementType)
			fmt.Fprintf(b, "\tordinals := t.state.Elements(ordinal)\n")
			fmt.Fprintf(b, "\tout := make([]%s, 0, len(ordinals))\n", elementType)
			fmt.Fprintf(b, "\tfor _, refOrdinal := range ordinals {\n")
			fmt.Fprintf(b, "\t\tvalue, ok := New%s(t.engine, refOrdinal)\n", elementType)
			fmt.Fprintf(b, "\t\tif ok { out = append(out, value) }\n")
			fmt.Fprintf(b, "\t}\n")
			fmt.Fprintf(b, "\treturn out\n}\n\n")
		}
	case schema.MapKind:
		entryType := typeName + "Entry"
		fmt.Fprintf(b, "type %s struct {\n\tengine read.Engine\n\tstate *read.MapState\n}\n\n", typeAPIName)
		fmt.Fprintf(b, "func New%s(engine read.Engine) (%s, bool) {\n", typeAPIName, typeAPIName)
		fmt.Fprintf(b, "\ttyp, ok := engine.Type(%q)\n", s.Name)
		fmt.Fprintf(b, "\tif !ok || typ.Map == nil { return %s{}, false }\n", typeAPIName)
		fmt.Fprintf(b, "\treturn %s{engine: engine, state: typ.Map}, true\n}\n\n", typeAPIName)
		fmt.Fprintf(b, "func (a %s) %s() (%s, bool) { return New%s(a.engine) }\n\n", apiName, typeAPIName, typeAPIName, typeAPIName)
		fmt.Fprintf(b, "func (t %s) Get(ordinal int32) (%s, bool) { return New%s(t.engine, ordinal) }\n\n", typeAPIName, typeName, typeName)
		fmt.Fprintf(b, "func (t %s) Ordinals() []int32 {\n", typeAPIName)
		fmt.Fprintf(b, "\tif t.state == nil || t.state.MaxOrdinal < 0 { return nil }\n")
		fmt.Fprintf(b, "\tordinals := make([]int32, 0, int(t.state.MaxOrdinal)+1)\n")
		fmt.Fprintf(b, "\tfor ordinal := int32(0); ordinal <= t.state.MaxOrdinal; ordinal++ {\n")
		fmt.Fprintf(b, "\t\tif t.state.IsPopulated(ordinal) { ordinals = append(ordinals, ordinal) }\n")
		fmt.Fprintf(b, "\t}\n")
		fmt.Fprintf(b, "\treturn ordinals\n}\n\n")
		fmt.Fprintf(b, "func (t %s) Records() []%s {\n", typeAPIName, typeName)
		fmt.Fprintf(b, "\tordinals := t.Ordinals()\n")
		fmt.Fprintf(b, "\tout := make([]%s, 0, len(ordinals))\n", typeName)
		fmt.Fprintf(b, "\tfor _, ordinal := range ordinals {\n")
		fmt.Fprintf(b, "\t\tvalue, ok := New%s(t.engine, ordinal)\n", typeName)
		fmt.Fprintf(b, "\t\tif ok { out = append(out, value) }\n")
		fmt.Fprintf(b, "\t}\n")
		fmt.Fprintf(b, "\treturn out\n}\n\n")
		fmt.Fprintf(b, "func (t %s) ForEach(fn func(%s) bool) {\n", typeAPIName, typeName)
		fmt.Fprintf(b, "\tfor _, ordinal := range t.Ordinals() {\n")
		fmt.Fprintf(b, "\t\tvalue, ok := New%s(t.engine, ordinal)\n", typeName)
		fmt.Fprintf(b, "\t\tif !ok { continue }\n")
		fmt.Fprintf(b, "\t\tif !fn(value) { return }\n")
		fmt.Fprintf(b, "\t}\n")
		fmt.Fprintf(b, "}\n\n")
		fmt.Fprintf(b, "func (t %s) Entries(ordinal int32) []read.MapEntry { return t.state.Entries(ordinal) }\n\n", typeAPIName)
		fmt.Fprintf(b, "func (t %s) Len(ordinal int32) int { return len(t.state.Entries(ordinal)) }\n\n", typeAPIName)
		fmt.Fprintf(b, "func (t %s) TypedEntries(ordinal int32) []%s {\n", typeAPIName, entryType)
		fmt.Fprintf(b, "\tentries := t.state.Entries(ordinal)\n")
		fmt.Fprintf(b, "\tout := make([]%s, 0, len(entries))\n", entryType)
		fmt.Fprintf(b, "\tfor _, entry := range entries {\n")
		fmt.Fprintf(b, "\t\tout = append(out, %s{engine: t.engine, keyOrdinal: entry.KeyOrdinal, valueOrdinal: entry.ValueOrdinal})\n", entryType)
		fmt.Fprintf(b, "\t}\n")
		fmt.Fprintf(b, "\treturn out\n}\n\n")
	}
}

func writeTypeNameConstants(b *bytes.Buffer, schemas []schema.Schema) {
	for _, s := range schemas {
		fmt.Fprintf(b, "const %sHollowTypeName = %q\n\n", exportName(s.Name), s.Name)
	}
}

type shortcutStep struct {
	ObjectType string
	Field      schema.Field
}

type referenceShortcut struct {
	SourceField schema.Field
	Steps       []shortcutStep
	LeafType    schema.FieldType
}

func (ctx generationContext) referenceShortcutsForObject(s schema.Schema) []referenceShortcut {
	shortcuts := make([]referenceShortcut, 0, len(s.Fields))
	for _, field := range s.Fields {
		shortcut, ok := ctx.referenceShortcutForField(field)
		if ok {
			shortcuts = append(shortcuts, shortcut)
		}
	}
	return shortcuts
}

func (ctx generationContext) referenceShortcutForField(field schema.Field) (referenceShortcut, bool) {
	if field.Type != schema.Reference || field.ReferencedType == "" {
		return referenceShortcut{}, false
	}
	steps := []shortcutStep{}
	currentType := field.ReferencedType
	visited := map[string]bool{}
	for {
		if visited[currentType] {
			return referenceShortcut{}, false
		}
		visited[currentType] = true
		currentSchema, ok := ctx.schemas[currentType]
		if !ok || currentSchema.Kind != schema.ObjectKind || len(currentSchema.Fields) != 1 {
			return referenceShortcut{}, false
		}
		stepField := currentSchema.Fields[0]
		steps = append(steps, shortcutStep{ObjectType: currentType, Field: stepField})
		if stepField.Type == schema.Reference {
			if stepField.ReferencedType == "" {
				return referenceShortcut{}, false
			}
			currentType = stepField.ReferencedType
			continue
		}
		if !isShortcutLeafType(stepField.Type) {
			return referenceShortcut{}, false
		}
		return referenceShortcut{SourceField: field, Steps: steps, LeafType: stepField.Type}, true
	}
}

func isShortcutLeafType(t schema.FieldType) bool {
	switch t {
	case schema.Int, schema.Long, schema.Boolean, schema.Float, schema.Double, schema.String, schema.Bytes:
		return true
	default:
		return false
	}
}

func shortcutTypeSuffix(t schema.FieldType) string {
	switch t {
	case schema.Int:
		return "Int32"
	case schema.Long:
		return "Int64"
	case schema.Boolean:
		return "Bool"
	case schema.Float:
		return "Float32"
	case schema.Double:
		return "Float64"
	case schema.String:
		return "String"
	case schema.Bytes:
		return "Bytes"
	default:
		return "Value"
	}
}

func shortcutReturnType(t schema.FieldType) (string, string) {
	switch t {
	case schema.Int:
		return "int32", "0"
	case schema.Long:
		return "int64", "0"
	case schema.Boolean:
		return "bool", "false"
	case schema.Float:
		return "float32", "0"
	case schema.Double:
		return "float64", "0"
	case schema.String:
		return "string", "\"\""
	case schema.Bytes:
		return "[]byte", "nil"
	default:
		return "any", "nil"
	}
}

func shortcutLeafReadExpr(stateVar string, fieldType schema.FieldType, fieldName string, ordinalVar string) string {
	switch fieldType {
	case schema.Int:
		return fmt.Sprintf("%s.ReadInt(%s, %q)", stateVar, ordinalVar, fieldName)
	case schema.Long:
		return fmt.Sprintf("%s.ReadLong(%s, %q)", stateVar, ordinalVar, fieldName)
	case schema.Boolean:
		return fmt.Sprintf("%s.ReadBool(%s, %q)", stateVar, ordinalVar, fieldName)
	case schema.Float:
		return fmt.Sprintf("%s.ReadFloat(%s, %q)", stateVar, ordinalVar, fieldName)
	case schema.Double:
		return fmt.Sprintf("%s.ReadDouble(%s, %q)", stateVar, ordinalVar, fieldName)
	case schema.String:
		return fmt.Sprintf("%s.ReadString(%s, %q)", stateVar, ordinalVar, fieldName)
	case schema.Bytes:
		return fmt.Sprintf("%s.ReadBytes(%s, %q)", stateVar, ordinalVar, fieldName)
	default:
		return "nil, false"
	}
}

func writeObjectShortcutAccessor(b *bytes.Buffer, typeName string, methodName string, shortcut referenceShortcut) {
	returnType, zero := shortcutReturnType(shortcut.LeafType)
	fmt.Fprintf(b, "func (r %s) %s() (%s, bool) {\n", typeName, methodName, returnType)
	fmt.Fprintf(b, "\tcurrentOrdinal, ok := r.state.ReadOrdinal(r.ordinal, %q)\n", shortcut.SourceField.Name)
	fmt.Fprintf(b, "\tif !ok { return %s, false }\n", zero)
	for idx, step := range shortcut.Steps {
		fmt.Fprintf(b, "\ttyp%d, ok := r.engine.Type(%q)\n", idx, step.ObjectType)
		fmt.Fprintf(b, "\tif !ok || typ%d.Object == nil { return %s, false }\n", idx, zero)
		fmt.Fprintf(b, "\tstate%d := typ%d.Object\n", idx, idx)
		if idx == len(shortcut.Steps)-1 {
			fmt.Fprintf(b, "\treturn %s\n", shortcutLeafReadExpr(fmt.Sprintf("state%d", idx), step.Field.Type, step.Field.Name, "currentOrdinal"))
		} else {
			fmt.Fprintf(b, "\tcurrentOrdinal, ok = state%d.ReadOrdinal(currentOrdinal, %q)\n", idx, step.Field.Name)
			fmt.Fprintf(b, "\tif !ok { return %s, false }\n", zero)
		}
	}
	fmt.Fprintf(b, "}\n\n")
}

func writeTypeAPIShortcutAccessor(b *bytes.Buffer, typeAPIName string, methodName string, shortcut referenceShortcut) {
	returnType, zero := shortcutReturnType(shortcut.LeafType)
	fmt.Fprintf(b, "func (t %s) %s(ordinal int32) (%s, bool) {\n", typeAPIName, methodName, returnType)
	fmt.Fprintf(b, "\tcurrentOrdinal, ok := t.state.ReadOrdinal(ordinal, %q)\n", shortcut.SourceField.Name)
	fmt.Fprintf(b, "\tif !ok { return %s, false }\n", zero)
	for idx, step := range shortcut.Steps {
		fmt.Fprintf(b, "\ttyp%d, ok := t.engine.Type(%q)\n", idx, step.ObjectType)
		fmt.Fprintf(b, "\tif !ok || typ%d.Object == nil { return %s, false }\n", idx, zero)
		fmt.Fprintf(b, "\tstate%d := typ%d.Object\n", idx, idx)
		if idx == len(shortcut.Steps)-1 {
			fmt.Fprintf(b, "\treturn %s\n", shortcutLeafReadExpr(fmt.Sprintf("state%d", idx), step.Field.Type, step.Field.Name, "currentOrdinal"))
		} else {
			fmt.Fprintf(b, "\tcurrentOrdinal, ok = state%d.ReadOrdinal(currentOrdinal, %q)\n", idx, step.Field.Name)
			fmt.Fprintf(b, "\tif !ok { return %s, false }\n", zero)
		}
	}
	fmt.Fprintf(b, "}\n\n")
}

func writeTypeRecordHelpers(b *bytes.Buffer, apiName string, s schema.Schema) {
	typeName := exportName(s.Name)
	switch s.Kind {
	case schema.ObjectKind:
		fmt.Fprintf(b, "func (a %s) %sOrdinals() []int32 {\n", apiName, typeName)
		fmt.Fprintf(b, "\ttyp, ok := a.engine.Type(%q)\n", s.Name)
		fmt.Fprintf(b, "\tif !ok || typ.Object == nil { return nil }\n")
		fmt.Fprintf(b, "\tif typ.Object.MaxOrdinal < 0 { return nil }\n")
		fmt.Fprintf(b, "\tordinals := make([]int32, 0, int(typ.Object.MaxOrdinal)+1)\n")
		fmt.Fprintf(b, "\tfor ordinal := int32(0); ordinal <= typ.Object.MaxOrdinal; ordinal++ {\n")
		fmt.Fprintf(b, "\t\tif typ.Object.IsPopulated(ordinal) { ordinals = append(ordinals, ordinal) }\n")
		fmt.Fprintf(b, "\t}\n")
		fmt.Fprintf(b, "\treturn ordinals\n}\n\n")
	case schema.ListKind:
		fmt.Fprintf(b, "func (a %s) %sOrdinals() []int32 {\n", apiName, typeName)
		fmt.Fprintf(b, "\ttyp, ok := a.engine.Type(%q)\n", s.Name)
		fmt.Fprintf(b, "\tif !ok || typ.List == nil { return nil }\n")
		fmt.Fprintf(b, "\tif typ.List.MaxOrdinal < 0 { return nil }\n")
		fmt.Fprintf(b, "\tordinals := make([]int32, 0, int(typ.List.MaxOrdinal)+1)\n")
		fmt.Fprintf(b, "\tfor ordinal := int32(0); ordinal <= typ.List.MaxOrdinal; ordinal++ {\n")
		fmt.Fprintf(b, "\t\tif typ.List.IsPopulated(ordinal) { ordinals = append(ordinals, ordinal) }\n")
		fmt.Fprintf(b, "\t}\n")
		fmt.Fprintf(b, "\treturn ordinals\n}\n\n")
	case schema.SetKind:
		fmt.Fprintf(b, "func (a %s) %sOrdinals() []int32 {\n", apiName, typeName)
		fmt.Fprintf(b, "\ttyp, ok := a.engine.Type(%q)\n", s.Name)
		fmt.Fprintf(b, "\tif !ok || typ.Set == nil { return nil }\n")
		fmt.Fprintf(b, "\tif typ.Set.MaxOrdinal < 0 { return nil }\n")
		fmt.Fprintf(b, "\tordinals := make([]int32, 0, int(typ.Set.MaxOrdinal)+1)\n")
		fmt.Fprintf(b, "\tfor ordinal := int32(0); ordinal <= typ.Set.MaxOrdinal; ordinal++ {\n")
		fmt.Fprintf(b, "\t\tif typ.Set.IsPopulated(ordinal) { ordinals = append(ordinals, ordinal) }\n")
		fmt.Fprintf(b, "\t}\n")
		fmt.Fprintf(b, "\treturn ordinals\n}\n\n")
	case schema.MapKind:
		fmt.Fprintf(b, "func (a %s) %sOrdinals() []int32 {\n", apiName, typeName)
		fmt.Fprintf(b, "\ttyp, ok := a.engine.Type(%q)\n", s.Name)
		fmt.Fprintf(b, "\tif !ok || typ.Map == nil { return nil }\n")
		fmt.Fprintf(b, "\tif typ.Map.MaxOrdinal < 0 { return nil }\n")
		fmt.Fprintf(b, "\tordinals := make([]int32, 0, int(typ.Map.MaxOrdinal)+1)\n")
		fmt.Fprintf(b, "\tfor ordinal := int32(0); ordinal <= typ.Map.MaxOrdinal; ordinal++ {\n")
		fmt.Fprintf(b, "\t\tif typ.Map.IsPopulated(ordinal) { ordinals = append(ordinals, ordinal) }\n")
		fmt.Fprintf(b, "\t}\n")
		fmt.Fprintf(b, "\treturn ordinals\n}\n\n")
	default:
		return
	}
	fmt.Fprintf(b, "func (a %s) %sRecords() []%s {\n", apiName, typeName, typeName)
	fmt.Fprintf(b, "\tordinals := a.%sOrdinals()\n", typeName)
	fmt.Fprintf(b, "\tout := make([]%s, 0, len(ordinals))\n", typeName)
	fmt.Fprintf(b, "\tfor _, ordinal := range ordinals {\n")
	fmt.Fprintf(b, "\t\tvalue, ok := New%s(a.engine, ordinal)\n", typeName)
	fmt.Fprintf(b, "\t\tif ok { out = append(out, value) }\n")
	fmt.Fprintf(b, "\t}\n")
	fmt.Fprintf(b, "\treturn out\n}\n\n")
	fmt.Fprintf(b, "func (a %s) ForEach%s(fn func(%s) bool) {\n", apiName, typeName, typeName)
	fmt.Fprintf(b, "\tfor _, ordinal := range a.%sOrdinals() {\n", typeName)
	fmt.Fprintf(b, "\t\tvalue, ok := New%s(a.engine, ordinal)\n", typeName)
	fmt.Fprintf(b, "\t\tif !ok { continue }\n")
	fmt.Fprintf(b, "\t\tif !fn(value) { return }\n")
	fmt.Fprintf(b, "\t}\n")
	fmt.Fprintf(b, "}\n\n")
}

func writeObjectIndexHelpers(b *bytes.Buffer, apiName string, s schema.Schema) {
	typeName := exportName(s.Name)
	fmt.Fprintf(b, "func (a %s) %sFieldIndex(fields ...string) (*index.FieldIndex, error) {\n", apiName, typeName)
	fmt.Fprintf(b, "\treturn index.NewFieldIndex(a.engine, %q, fields...)\n}\n\n", s.Name)
	fmt.Fprintf(b, "func (a %s) %sUniqueKeyIndex(fields ...string) (*index.UniqueKey, error) {\n", apiName, typeName)
	fmt.Fprintf(b, "\treturn index.NewUniqueKey(a.engine, %q, fields...)\n}\n\n", s.Name)
	fmt.Fprintf(b, "func (a %s) Find%sOrdinalsByField(fields []string, values ...any) []int32 {\n", apiName, typeName)
	fmt.Fprintf(b, "\tidx, err := a.%sFieldIndex(fields...)\n", typeName)
	fmt.Fprintf(b, "\tif err != nil { return nil }\n")
	fmt.Fprintf(b, "\treturn idx.Find(values...)\n}\n\n")
	fmt.Fprintf(b, "func (a %s) Find%sMatchesByField(fields []string, values ...any) []%s {\n", apiName, typeName, typeName)
	fmt.Fprintf(b, "\tordinals := a.Find%sOrdinalsByField(fields, values...)\n", typeName)
	fmt.Fprintf(b, "\tout := make([]%s, 0, len(ordinals))\n", typeName)
	fmt.Fprintf(b, "\tfor _, ordinal := range ordinals {\n")
	fmt.Fprintf(b, "\t\tvalue, ok := New%s(a.engine, ordinal)\n", typeName)
	fmt.Fprintf(b, "\t\tif ok { out = append(out, value) }\n")
	fmt.Fprintf(b, "\t}\n")
	fmt.Fprintf(b, "\treturn out\n}\n\n")
	for _, matcher := range objectFieldMatchers(s) {
		fmt.Fprintf(b, "func (a %s) Find%sOrdinalsBy%s(value %s) []int32 {\n", apiName, typeName, matcher.MethodSuffix, matcher.GoType)
		fmt.Fprintf(b, "\treturn a.Find%sOrdinalsByField([]string{%q}, value)\n}\n\n", typeName, matcher.FieldName)
		fmt.Fprintf(b, "func (a %s) Find%sMatchesBy%s(value %s) []%s {\n", apiName, typeName, matcher.MethodSuffix, matcher.GoType, typeName)
		fmt.Fprintf(b, "\treturn a.Find%sMatchesByField([]string{%q}, value)\n}\n\n", typeName, matcher.FieldName)
		fmt.Fprintf(b, "func (a %s) Find%sFirstBy%s(value %s) (%s, bool) {\n", apiName, typeName, matcher.MethodSuffix, matcher.GoType, typeName)
		fmt.Fprintf(b, "\tmatches := a.Find%sMatchesBy%s(value)\n", typeName, matcher.MethodSuffix)
		fmt.Fprintf(b, "\tif len(matches) == 0 { return %s{}, false }\n", typeName)
		fmt.Fprintf(b, "\treturn matches[0], true\n}\n\n")
	}
	fmt.Fprintf(b, "func (a %s) Find%sByUniqueKey(fields []string, values ...any) (%s, bool) {\n", apiName, typeName, typeName)
	fmt.Fprintf(b, "\tidx, err := a.%sUniqueKeyIndex(fields...)\n", typeName)
	fmt.Fprintf(b, "\tif err != nil { return %s{}, false }\n", typeName)
	fmt.Fprintf(b, "\tordinal, ok := idx.Find(values...)\n")
	fmt.Fprintf(b, "\tif !ok { return %s{}, false }\n", typeName)
	fmt.Fprintf(b, "\treturn New%s(a.engine, ordinal)\n}\n\n", typeName)
}

func writeObjectDataAccessor(b *bytes.Buffer, apiName string, s schema.Schema, ctx generationContext) {
	typeName := exportName(s.Name)
	accessorName := typeName + "DataAccessor"
	typeAPIName := typeName + "TypeAPI"
	fmt.Fprintf(b, "type %s struct {\n\tapi %s\n}\n\n", accessorName, apiName)
	fmt.Fprintf(b, "func New%s(api %s) %s {\n", accessorName, apiName, accessorName)
	fmt.Fprintf(b, "\treturn %s{api: api}\n}\n\n", accessorName)
	fmt.Fprintf(b, "func (a %s) %sDataAccessor() %s { return New%s(a) }\n\n", apiName, typeName, accessorName, accessorName)
	fmt.Fprintf(b, "func (d %s) TypeAPI() (%s, bool) { return d.api.%s() }\n\n", accessorName, typeAPIName, typeAPIName)
	fmt.Fprintf(b, "func (d %s) Ordinals() []int32 { return d.api.%sOrdinals() }\n\n", accessorName, typeName)
	fmt.Fprintf(b, "func (d %s) Records() []%s { return d.api.%sRecords() }\n\n", accessorName, typeName, typeName)
	fmt.Fprintf(b, "func (d %s) ForEach(fn func(%s) bool) { d.api.ForEach%s(fn) }\n\n", accessorName, typeName, typeName)
	fmt.Fprintf(b, "func (d %s) FieldIndex(fields ...string) (*index.FieldIndex, error) { return d.api.%sFieldIndex(fields...) }\n\n", accessorName, typeName)
	fmt.Fprintf(b, "func (d %s) UniqueKeyIndex(fields ...string) (*index.UniqueKey, error) { return d.api.%sUniqueKeyIndex(fields...) }\n\n", accessorName, typeName)
	fmt.Fprintf(b, "func (d %s) FindOrdinalsByField(fields []string, values ...any) []int32 {\n", accessorName)
	fmt.Fprintf(b, "\treturn d.api.Find%sOrdinalsByField(fields, values...)\n}\n\n", typeName)
	fmt.Fprintf(b, "func (d %s) FindMatchesByField(fields []string, values ...any) []%s {\n", accessorName, typeName)
	fmt.Fprintf(b, "\treturn d.api.Find%sMatchesByField(fields, values...)\n}\n\n", typeName)
	for _, matcher := range objectFieldMatchers(s) {
		fmt.Fprintf(b, "func (d %s) FindOrdinalsBy%s(value %s) []int32 {\n", accessorName, matcher.MethodSuffix, matcher.GoType)
		fmt.Fprintf(b, "\treturn d.api.Find%sOrdinalsBy%s(value)\n}\n\n", typeName, matcher.MethodSuffix)
		fmt.Fprintf(b, "func (d %s) FindMatchesBy%s(value %s) []%s {\n", accessorName, matcher.MethodSuffix, matcher.GoType, typeName)
		fmt.Fprintf(b, "\treturn d.api.Find%sMatchesBy%s(value)\n}\n\n", typeName, matcher.MethodSuffix)
		fmt.Fprintf(b, "func (d %s) FindFirstBy%s(value %s) (%s, bool) {\n", accessorName, matcher.MethodSuffix, matcher.GoType, typeName)
		fmt.Fprintf(b, "\treturn d.api.Find%sFirstBy%s(value)\n}\n\n", typeName, matcher.MethodSuffix)
	}
	fmt.Fprintf(b, "func (d %s) FindByUniqueKey(fields []string, values ...any) (%s, bool) {\n", accessorName, typeName)
	fmt.Fprintf(b, "\treturn d.api.Find%sByUniqueKey(fields, values...)\n}\n\n", typeName)
	if len(s.PrimaryKey) > 0 {
		fmt.Fprintf(b, "func (d %s) PrimaryKeyFields() []string { return d.api.%sPrimaryKeyFields() }\n\n", accessorName, typeName)
		fmt.Fprintf(b, "func (d %s) PrimaryKeyIndex() (*index.FieldIndex, error) { return d.api.%sPrimaryKeyIndex() }\n\n", accessorName, typeName)
		args, typed := ctx.primaryKeyArgs(s)
		if typed {
			fmt.Fprintf(b, "func (d %s) FindByPrimaryKey(", accessorName)
			for i, arg := range args {
				if i > 0 {
					b.WriteString(", ")
				}
				fmt.Fprintf(b, "%s %s", arg.Name, arg.GoType)
			}
			fmt.Fprintf(b, ") (%s, bool) {\n", typeName)
			fmt.Fprintf(b, "\treturn d.api.Find%sByPrimaryKey(", typeName)
			for i, arg := range args {
				if i > 0 {
					b.WriteString(", ")
				}
				b.WriteString(arg.Name)
			}
			fmt.Fprintf(b, ")\n}\n\n")
		} else {
			fmt.Fprintf(b, "func (d %s) FindByPrimaryKey(values ...any) (%s, bool) {\n", accessorName, typeName)
			fmt.Fprintf(b, "\tidx, err := d.PrimaryKeyIndex()\n")
			fmt.Fprintf(b, "\tif err != nil { return %s{}, false }\n", typeName)
			fmt.Fprintf(b, "\tmatches := idx.Find(values...)\n")
			fmt.Fprintf(b, "\tif len(matches) == 0 { return %s{}, false }\n", typeName)
			fmt.Fprintf(b, "\treturn New%s(d.api.engine, matches[0])\n}\n\n", typeName)
		}
	}
}

type objectFieldMatcher struct {
	FieldName    string
	MethodSuffix string
	GoType       string
}

func objectFieldMatchers(s schema.Schema) []objectFieldMatcher {
	matchers := make([]objectFieldMatcher, 0, len(s.Fields))
	used := map[string]int{}
	for _, field := range s.Fields {
		goType, ok := goTypeForPrimaryKeyFieldType(field.Type)
		if !ok {
			continue
		}
		suffix := exportName(field.Name)
		if field.Type == schema.Reference {
			suffix += "Ordinal"
		}
		count := used[suffix]
		used[suffix] = count + 1
		if count > 0 {
			suffix = fmt.Sprintf("%s%d", suffix, count+1)
		}
		matchers = append(matchers, objectFieldMatcher{
			FieldName:    field.Name,
			MethodSuffix: suffix,
			GoType:       goType,
		})
	}
	return matchers
}

func writePrimaryKeyHelpers(b *bytes.Buffer, apiName string, objectSchema schema.Schema, ctx generationContext) {
	typeName := exportName(objectSchema.Name)
	fmt.Fprintf(b, "func (a %s) %sPrimaryKeyFields() []string { return []string{", apiName, typeName)
	for i, field := range objectSchema.PrimaryKey {
		if i > 0 {
			b.WriteString(", ")
		}
		fmt.Fprintf(b, "%q", field)
	}
	b.WriteString("} }\n\n")
	fmt.Fprintf(b, "func (a %s) %sPrimaryKeyIndex() (*index.FieldIndex, error) {\n", apiName, typeName)
	fmt.Fprintf(b, "\treturn index.NewFieldIndex(a.engine, %q", objectSchema.Name)
	for _, field := range objectSchema.PrimaryKey {
		fmt.Fprintf(b, ", %q", field)
	}
	fmt.Fprintf(b, ")\n}\n\n")

	args, typed := ctx.primaryKeyArgs(objectSchema)
	if typed {
		fmt.Fprintf(b, "func (a %s) Find%sByPrimaryKey(", apiName, typeName)
		for i, arg := range args {
			if i > 0 {
				b.WriteString(", ")
			}
			fmt.Fprintf(b, "%s %s", arg.Name, arg.GoType)
		}
		fmt.Fprintf(b, ") (%s, bool) {\n", typeName)
	} else {
		fmt.Fprintf(b, "func (a %s) Find%sByPrimaryKey(values ...any) (%s, bool) {\n", apiName, typeName, typeName)
	}
	fmt.Fprintf(b, "\tidx, err := a.%sPrimaryKeyIndex()\n", typeName)
	fmt.Fprintf(b, "\tif err != nil { return %s{}, false }\n", typeName)
	if typed {
		fmt.Fprintf(b, "\tmatches := idx.Find(")
		for i, arg := range args {
			if i > 0 {
				b.WriteString(", ")
			}
			b.WriteString(arg.Name)
		}
		fmt.Fprintf(b, ")\n")
	} else {
		fmt.Fprintf(b, "\tmatches := idx.Find(values...)\n")
	}
	fmt.Fprintf(b, "\tif len(matches) == 0 { return %s{}, false }\n", typeName)
	fmt.Fprintf(b, "\treturn New%s(a.engine, matches[0])\n}\n\n", typeName)
}

type primaryKeyArg struct {
	Name   string
	GoType string
}

func (ctx generationContext) primaryKeyArgs(objectSchema schema.Schema) ([]primaryKeyArg, bool) {
	args := make([]primaryKeyArg, 0, len(objectSchema.PrimaryKey))
	names := map[string]int{}
	for i, path := range objectSchema.PrimaryKey {
		fieldType, ok := ctx.resolvePrimaryKeyFieldType(objectSchema, path)
		if !ok {
			return args, false
		}
		goType, ok := goTypeForPrimaryKeyFieldType(fieldType)
		if !ok {
			return args, false
		}
		args = append(args, primaryKeyArg{
			Name:   uniquePrimaryKeyArgName(path, i, names),
			GoType: goType,
		})
	}
	return args, true
}

func goTypeForPrimaryKeyFieldType(t schema.FieldType) (string, bool) {
	switch t {
	case schema.Int:
		return "int32", true
	case schema.Long:
		return "int64", true
	case schema.Boolean:
		return "bool", true
	case schema.String:
		return "string", true
	case schema.Reference:
		return "int32", true
	default:
		return "", false
	}
}

func (ctx generationContext) resolvePrimaryKeyFieldType(objectSchema schema.Schema, path string) (schema.FieldType, bool) {
	current := objectSchema
	parts := strings.Split(path, ".")
	for idx, raw := range parts {
		segment := strings.TrimSpace(raw)
		if segment == "" {
			return "", false
		}
		field, ok := objectFieldByName(current.Fields, segment)
		if !ok {
			return "", false
		}
		last := idx == len(parts)-1
		if last {
			return field.Type, true
		}
		if field.Type != schema.Reference {
			return "", false
		}
		next, ok := ctx.schemas[field.ReferencedType]
		if !ok || next.Kind != schema.ObjectKind {
			return "", false
		}
		current = next
	}
	return "", false
}

func objectFieldByName(fields []schema.Field, name string) (schema.Field, bool) {
	for _, field := range fields {
		if field.Name == name {
			return field, true
		}
	}
	return schema.Field{}, false
}

func uniquePrimaryKeyArgName(path string, idx int, used map[string]int) string {
	base := primaryKeyArgBase(path, idx)
	count := used[base]
	used[base] = count + 1
	if count == 0 {
		return base
	}
	return fmt.Sprintf("%s%d", base, count+1)
}

func primaryKeyArgBase(path string, idx int) string {
	parts := strings.Split(path, ".")
	last := strings.TrimSpace(parts[len(parts)-1])
	if last == "" {
		return fmt.Sprintf("key%d", idx+1)
	}
	name := exportName(last)
	if name == "" {
		return fmt.Sprintf("key%d", idx+1)
	}
	return lowerInitial(name)
}

func lowerInitial(value string) string {
	if value == "" {
		return value
	}
	runes := []rune(value)
	runes[0] = unicode.ToLower(runes[0])
	return string(runes)
}

func exportName(name string) string {
	var b strings.Builder
	nextUpper := true
	for _, r := range name {
		if !unicode.IsLetter(r) && !unicode.IsDigit(r) {
			nextUpper = true
			continue
		}
		if nextUpper {
			b.WriteRune(unicode.ToUpper(r))
			nextUpper = false
		} else {
			b.WriteRune(r)
		}
	}
	if b.Len() == 0 {
		return "Record"
	}
	return b.String()
}
