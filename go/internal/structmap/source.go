// SPDX-License-Identifier: Apache-2.0

package structmap

import (
	"fmt"
	"go/ast"
	"go/build"
	"go/constant"
	"go/importer"
	"go/parser"
	"go/token"
	"go/types"
	"path/filepath"
	"reflect"
	"slices"
	"strings"
)

// SourcePackage is a Go package type-checked from source, for mapping the
// structs it declares without compiling it (hollow-codegen --go-source).
type SourcePackage struct {
	pkg     *types.Package
	info    *types.Info
	methods map[*types.Func]*ast.FuncDecl
	structs []string // the struct types the requested file declares
}

// LoadSource type-checks the package of the Go file at path (the file and
// the other non-test files of its directory that belong to the same
// package) and reports the struct types the file declares. Imported
// packages are type-checked from source too.
func LoadSource(path string) (*SourcePackage, error) {
	fset := token.NewFileSet()
	file, err := parser.ParseFile(fset, path, nil, parser.SkipObjectResolution)
	if err != nil {
		return nil, err
	}
	files := []*ast.File{file}
	dir := filepath.Dir(path)
	if bp, err := build.Default.ImportDir(dir, 0); err == nil && bp.Name == file.Name.Name {
		abs, _ := filepath.Abs(path)
		for _, name := range bp.GoFiles {
			other := filepath.Join(dir, name)
			if o, _ := filepath.Abs(other); o == abs {
				continue
			}
			f, err := parser.ParseFile(fset, other, nil, parser.SkipObjectResolution)
			if err != nil {
				return nil, err
			}
			files = append(files, f)
		}
	}
	info := &types.Info{Defs: map[*ast.Ident]types.Object{}, Types: map[ast.Expr]types.TypeAndValue{}}
	conf := types.Config{Importer: importer.ForCompiler(fset, "source", nil)}
	pkg, err := conf.Check(file.Name.Name, fset, files, info)
	if err != nil {
		return nil, fmt.Errorf("type-check %s: %w", path, err)
	}
	p := &SourcePackage{pkg: pkg, info: info, methods: map[*types.Func]*ast.FuncDecl{}}
	for _, f := range files {
		for _, decl := range f.Decls {
			if fd, ok := decl.(*ast.FuncDecl); ok && fd.Recv != nil {
				if fn, ok := info.Defs[fd.Name].(*types.Func); ok {
					p.methods[fn] = fd
				}
			}
		}
	}
	for _, decl := range file.Decls {
		gen, ok := decl.(*ast.GenDecl)
		if !ok || gen.Tok != token.TYPE {
			continue
		}
		for _, spec := range gen.Specs {
			ts := spec.(*ast.TypeSpec)
			if _, isStruct := ts.Type.(*ast.StructType); isStruct && ts.TypeParams == nil {
				p.structs = append(p.structs, ts.Name.Name)
			}
		}
	}
	slices.Sort(p.structs)
	return p, nil
}

// StructNames returns the names of the struct types the file declares,
// sorted.
func (p *SourcePackage) StructNames() []string { return slices.Clone(p.structs) }

// Type returns the type the package declares as name.
func (p *SourcePackage) Type(name string) (Type, bool) {
	obj, ok := p.pkg.Scope().Lookup(name).(*types.TypeName)
	if !ok {
		return nil, false
	}
	return sourceType{obj.Type(), p}, true
}

type sourceType struct {
	t types.Type
	p *SourcePackage
}

func (s sourceType) under() types.Type { return types.Unalias(s.t).Underlying() }

func (s sourceType) Kind() Kind {
	if n, ok := types.Unalias(s.t).(*types.Named); ok {
		if obj := n.Obj(); obj.Pkg() != nil && obj.Pkg().Path() == "time" && obj.Name() == "Time" {
			return Time
		}
	}
	switch u := s.under().(type) {
	case *types.Basic:
		switch u.Kind() {
		case types.Bool:
			return Bool
		case types.Int:
			return Int
		case types.Int8:
			return Int8
		case types.Int16:
			return Int16
		case types.Int32:
			return Int32
		case types.Int64:
			return Int64
		case types.Uint:
			return Uint
		case types.Uint8:
			return Uint8
		case types.Uint16:
			return Uint16
		case types.Uint32:
			return Uint32
		case types.Uint64:
			return Uint64
		case types.Uintptr:
			return Uintptr
		case types.Float32:
			return Float32
		case types.Float64:
			return Float64
		case types.String:
			return String
		}
	case *types.Slice:
		if b, ok := u.Elem().Underlying().(*types.Basic); ok && b.Kind() == types.Uint8 {
			return Bytes
		}
		return Slice
	case *types.Map:
		return Map
	case *types.Struct:
		return Struct
	case *types.Pointer:
		return Pointer
	}
	return Unsupported
}

// Name returns the name of a defined type, with its type arguments for an
// instantiated generic type, as reflection reports it.
func (s sourceType) Name() string {
	n, ok := types.Unalias(s.t).(*types.Named)
	if !ok {
		return ""
	}
	name := n.Obj().Name()
	if args := n.TypeArgs(); args.Len() > 0 {
		parts := make([]string, args.Len())
		for i := range parts {
			parts[i] = types.TypeString(args.At(i), s.qualifier)
		}
		name += "[" + strings.Join(parts, ",") + "]"
	}
	return name
}

// qualifier qualifies names by package name, as reflection's String does.
func (s sourceType) qualifier(p *types.Package) string { return p.Name() }

func (s sourceType) String() string { return types.TypeString(s.t, s.qualifier) }

func (s sourceType) ID() any { return types.TypeString(s.t, nil) }

func (s sourceType) Elem() Type {
	switch u := s.under().(type) {
	case *types.Pointer:
		return sourceType{u.Elem(), s.p}
	case *types.Slice:
		return sourceType{u.Elem(), s.p}
	case *types.Map:
		return sourceType{u.Elem(), s.p}
	}
	return nil
}

func (s sourceType) Key() Type {
	if m, ok := s.under().(*types.Map); ok {
		return sourceType{m.Key(), s.p}
	}
	return nil
}

func (s sourceType) NumField() int {
	if st, ok := s.under().(*types.Struct); ok {
		return st.NumFields()
	}
	return 0
}

func (s sourceType) Field(i int) Field {
	st := s.under().(*types.Struct)
	v := st.Field(i)
	return Field{Name: v.Name(), Exported: v.Exported(), Embedded: v.Embedded(), Tag: reflect.StructTag(st.Tag(i)), Type: sourceType{v.Type(), s.p}}
}

// Method evaluates the method from its declaration, which must return a
// constant (a string or an int) or a []string literal of constants.
func (s sourceType) Method(name string) (any, bool, error) {
	sel := types.NewMethodSet(types.NewPointer(s.t)).Lookup(nil, name)
	if sel == nil {
		return nil, false, nil
	}
	fn := sel.Obj().(*types.Func)
	sig := fn.Signature()
	if sig.Params().Len() != 0 || sig.Results().Len() > 1 {
		return nil, true, fmt.Errorf("%s.%s must take no arguments and return at most one result, it is %s", s, name, sig)
	}
	if sig.Results().Len() == 0 {
		return nil, true, nil
	}
	decl, ok := s.p.methods[fn]
	if !ok {
		return nil, true, fmt.Errorf("%s.%s is declared outside the source package, so its result cannot be read from source", s, name)
	}
	fail := func() (any, bool, error) {
		return nil, true, fmt.Errorf("%s.%s: to be read from source, its body must be a single return of a constant or of a []string literal of constants", s, name)
	}
	if decl.Body == nil || len(decl.Body.List) != 1 {
		return fail()
	}
	ret, ok := decl.Body.List[0].(*ast.ReturnStmt)
	if !ok || len(ret.Results) != 1 {
		return fail()
	}
	expr := ret.Results[0]
	if tv := s.p.info.Types[expr]; tv.Value != nil {
		switch tv.Value.Kind() {
		case constant.String:
			return constant.StringVal(tv.Value), true, nil
		case constant.Int:
			if n, exact := constant.Int64Val(tv.Value); exact {
				return int(n), true, nil
			}
		}
		return fail()
	}
	lit, ok := ast.Unparen(expr).(*ast.CompositeLit)
	if !ok {
		return fail()
	}
	if sl, isSlice := s.p.info.Types[lit].Type.Underlying().(*types.Slice); !isSlice || !types.Identical(sl.Elem().Underlying(), types.Typ[types.String]) {
		return fail()
	}
	out := make([]string, 0, len(lit.Elts))
	for _, e := range lit.Elts {
		tv := s.p.info.Types[e]
		if tv.Value == nil || tv.Value.Kind() != constant.String {
			return fail()
		}
		out = append(out, constant.StringVal(tv.Value))
	}
	return out, true, nil
}
