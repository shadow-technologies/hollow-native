// SPDX-License-Identifier: Apache-2.0

package doccheck_test

import (
	"errors"
	"fmt"
	"go/ast"
	"go/build"
	"go/doc"
	"go/doc/comment"
	"go/parser"
	"go/token"
	"io/fs"
	"path"
	"path/filepath"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"testing"
	"unicode"
	"unicode/utf8"
)

const (
	modulePath = "github.com/shadow-technologies/hollow-native/go"
	moduleRoot = "../.."

	// minPackageDocLines is the shortest package comment accepted, in
	// non-blank lines.
	minPackageDocLines = 10
)

// nonPublic lists the top-level directories of the module whose packages are
// not part of its public API.
var nonPublic = []string{"internal", "parity", "perf"}

// pkg is one package of the module, parsed for documentation.
type pkg struct {
	importPath string
	dir        string
	isCommand  bool
	fset       *token.FileSet
	files      []*ast.File // non-test files
	pkgDocs    []token.Pos // positions of the package comments, by file
	tests      []*ast.File // test files of the package and of its _test package
	doc        *doc.Package
	syms       map[string]bool // exported names: "Name", "Type.Method", "Type.Field"
}

// TestDocumentation checks the documentation of every public package.
func TestDocumentation(t *testing.T) {
	pkgs := loadPublicPackages(t)
	if len(pkgs) < 10 {
		t.Fatalf("found only %d public packages under %s", len(pkgs), moduleRoot)
	}
	byPath := make(map[string]*pkg, len(pkgs))
	for _, p := range pkgs {
		byPath[p.importPath] = p
	}
	for _, p := range pkgs {
		t.Run(strings.TrimPrefix(strings.TrimPrefix(p.importPath, modulePath), "/"), func(t *testing.T) {
			c := &checker{report: func(msg string) { t.Error(msg) }, p: p, byPath: byPath}
			c.checkPackageComment()
			c.checkExamples()
			c.checkDecls()
		})
	}
}

func loadPublicPackages(t *testing.T) []*pkg {
	t.Helper()
	var pkgs []*pkg
	err := filepath.WalkDir(moduleRoot, func(dir string, d fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if !d.IsDir() {
			return nil
		}
		rel, err := filepath.Rel(moduleRoot, dir)
		if err != nil {
			return err
		}
		rel = filepath.ToSlash(rel)
		name := d.Name()
		if rel != "." && (strings.HasPrefix(name, ".") || strings.HasPrefix(name, "_") || name == "testdata") {
			return filepath.SkipDir
		}
		if slices.Contains(nonPublic, strings.Split(rel, "/")[0]) || name == "internal" {
			return filepath.SkipDir
		}
		bp, err := build.ImportDir(dir, 0)
		if err != nil {
			var noGo *build.NoGoError
			if errors.As(err, &noGo) {
				return nil
			}
			return err
		}
		importPath := modulePath
		if rel != "." {
			importPath = path.Join(modulePath, rel)
		}
		p, err := parsePackage(bp, importPath)
		if err != nil {
			return err
		}
		pkgs = append(pkgs, p)
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	return pkgs
}

func parsePackage(bp *build.Package, importPath string) (*pkg, error) {
	p := &pkg{
		importPath: importPath,
		dir:        bp.Dir,
		isCommand:  bp.Name == "main",
		fset:       token.NewFileSet(),
		syms:       map[string]bool{},
	}
	parse := func(names []string) ([]*ast.File, error) {
		var files []*ast.File
		for _, name := range names {
			f, err := parser.ParseFile(p.fset, filepath.Join(bp.Dir, name), nil, parser.ParseComments)
			if err != nil {
				return nil, err
			}
			files = append(files, f)
		}
		return files, nil
	}
	var err error
	if p.files, err = parse(bp.GoFiles); err != nil {
		return nil, err
	}
	if p.tests, err = parse(append(slices.Clone(bp.TestGoFiles), bp.XTestGoFiles...)); err != nil {
		return nil, err
	}
	// doc.NewFromFiles edits the files' comments, so note the package
	// comments first.
	for _, f := range p.files {
		if f.Doc != nil {
			p.pkgDocs = append(p.pkgDocs, f.Doc.Pos())
		}
	}
	// NewFromFiles takes the files' import paths for doc links, as
	// pkg.go.dev does, so a link resolves here exactly when it does there.
	if p.doc, err = doc.NewFromFiles(p.fset, p.files, importPath); err != nil {
		return nil, err
	}
	for _, v := range append(slices.Clone(p.doc.Consts), p.doc.Vars...) {
		for _, n := range v.Names {
			p.syms[n] = true
		}
	}
	for _, f := range p.doc.Funcs {
		p.syms[f.Name] = true
	}
	for _, typ := range p.doc.Types {
		p.syms[typ.Name] = true
		for _, v := range append(slices.Clone(typ.Consts), typ.Vars...) {
			for _, n := range v.Names {
				p.syms[n] = true
			}
		}
		for _, f := range typ.Funcs {
			p.syms[f.Name] = true
		}
		for _, m := range typ.Methods {
			p.syms[typ.Name+"."+m.Name] = true
		}
		for _, spec := range typ.Decl.Specs {
			ts, ok := spec.(*ast.TypeSpec)
			if !ok || ts.Name.Name != typ.Name {
				continue
			}
			switch tt := ts.Type.(type) {
			case *ast.StructType:
				for _, f := range tt.Fields.List {
					for _, n := range f.Names {
						p.syms[typ.Name+"."+n.Name] = true
					}
				}
			case *ast.InterfaceType:
				for _, f := range tt.Methods.List {
					for _, n := range f.Names {
						p.syms[typ.Name+"."+n.Name] = true
					}
				}
			}
		}
	}
	return p, nil
}

type checker struct {
	report func(msg string)
	p      *pkg
	byPath map[string]*pkg
}

func (c *checker) errorf(pos token.Pos, format string, args ...any) {
	where := c.p.dir
	if pos.IsValid() {
		position := c.p.fset.Position(pos)
		where = filepath.Base(position.Filename) + ":" + strconv.Itoa(position.Line)
	}
	c.report(fmt.Sprintf("%s: "+format, append([]any{where}, args...)...))
}

func (c *checker) checkPackageComment() {
	text := c.p.doc.Doc
	var pos token.Pos
	for _, docPos := range c.p.pkgDocs {
		if pos.IsValid() {
			c.errorf(docPos, "second package comment; keep one (in doc.go)")
		}
		pos = docPos
	}
	lines := 0
	for _, l := range strings.Split(text, "\n") {
		if strings.TrimSpace(l) != "" {
			lines++
		}
	}
	if lines < minPackageDocLines {
		c.errorf(pos, "package comment has %d lines, want at least %d", lines, minPackageDocLines)
	}
	want := "Package " + c.p.doc.Name + " "
	if c.p.isCommand {
		want = "" // A command's comment starts with the command's name.
	}
	if text != "" && !strings.HasPrefix(text, want) {
		c.errorf(pos, "package comment should start with %q", want)
	}
	c.checkLinks(pos, "package comment", text)
}

func (c *checker) checkExamples() {
	if c.p.isCommand {
		return
	}
	examples := doc.Examples(c.p.tests...)
	if len(examples) == 0 {
		c.errorf(token.NoPos, "no runnable example (func Example... in a _test.go file)")
	}
	for _, ex := range examples {
		if ex.Output == "" && !ex.EmptyOutput {
			c.errorf(ex.Code.Pos(), "Example%s has no // Output: comment, so go test does not run it", ex.Name)
		}
		if ex.Doc != "" {
			c.checkLinks(ex.Code.Pos(), "Example"+ex.Name, ex.Doc)
		}
	}
}

func (c *checker) checkDecls() {
	d := c.p.doc
	for _, v := range d.Consts {
		c.checkValue(v)
	}
	for _, v := range d.Vars {
		c.checkValue(v)
	}
	for _, f := range d.Funcs {
		c.checkFunc(f, "")
	}
	for _, typ := range d.Types {
		c.checkType(typ)
		for _, v := range typ.Consts {
			c.checkValue(v)
		}
		for _, v := range typ.Vars {
			c.checkValue(v)
		}
		for _, f := range typ.Funcs {
			c.checkFunc(f, "")
		}
		for _, m := range typ.Methods {
			c.checkFunc(m, typ.Name)
		}
	}
}

// startsWithName reports whether text starts with name, optionally after
// "A", "An" or "The".
func startsWithName(text, name string, article bool) bool {
	words := strings.Fields(text)
	trim := func(w string) string { return strings.TrimRight(w, ",.:;") }
	if len(words) > 0 && (trim(words[0]) == name || trim(words[0]) == name+"'s") {
		return true
	}
	if article && len(words) > 1 && (words[0] == "A" || words[0] == "An" || words[0] == "The") {
		return trim(words[1]) == name
	}
	return false
}

func (c *checker) checkFunc(f *doc.Func, recv string) {
	name := f.Name
	if recv != "" {
		name = recv + "." + f.Name
	}
	if strings.TrimSpace(f.Doc) == "" {
		c.errorf(f.Decl.Pos(), "%s has no doc comment", name)
		return
	}
	if !startsWithName(f.Doc, f.Name, false) {
		c.errorf(f.Decl.Pos(), "doc comment of %s should start with %q", name, f.Name)
	}
	c.checkLinks(f.Decl.Pos(), name, f.Doc)
}

func (c *checker) checkType(typ *doc.Type) {
	if strings.TrimSpace(typ.Doc) == "" {
		c.errorf(typ.Decl.Pos(), "type %s has no doc comment", typ.Name)
	} else {
		if !startsWithName(typ.Doc, typ.Name, true) {
			c.errorf(typ.Decl.Pos(), "doc comment of type %s should start with %q (or \"A %s\")", typ.Name, typ.Name, typ.Name)
		}
		c.checkLinks(typ.Decl.Pos(), typ.Name, typ.Doc)
	}
	for _, spec := range typ.Decl.Specs {
		ts, ok := spec.(*ast.TypeSpec)
		if !ok || ts.Name.Name != typ.Name {
			continue
		}
		switch tt := ts.Type.(type) {
		case *ast.StructType:
			for _, f := range tt.Fields.List {
				c.checkMember(typ.Name, "field", f)
			}
		case *ast.InterfaceType:
			for _, f := range tt.Methods.List {
				c.checkMember(typ.Name, "method", f)
			}
		}
	}
}

// checkMember checks an exported struct field or interface method: it needs
// a doc comment or a line comment, and a doc comment on a single name starts
// with that name.
func (c *checker) checkMember(typeName, kind string, f *ast.Field) {
	var exported []string
	for _, n := range f.Names {
		if n.IsExported() {
			exported = append(exported, n.Name)
		}
	}
	if len(exported) == 0 {
		return // embedded or unexported
	}
	if f.Doc == nil && f.Comment == nil {
		c.errorf(f.Pos(), "%s %s.%s has no comment", kind, typeName, exported[0])
		return
	}
	if f.Doc != nil && len(f.Names) == 1 && !startsWithName(f.Doc.Text(), exported[0], true) {
		c.errorf(f.Pos(), "doc comment of %s %s.%s should start with %q", kind, typeName, exported[0], exported[0])
	}
}

func (c *checker) checkValue(v *doc.Value) {
	decl := v.Decl
	var names []string
	for _, spec := range decl.Specs {
		for _, n := range spec.(*ast.ValueSpec).Names {
			if n.IsExported() {
				names = append(names, n.Name)
			}
		}
	}
	if len(names) == 0 {
		return
	}
	if strings.TrimSpace(v.Doc) != "" {
		if len(names) == 1 && !startsWithName(v.Doc, names[0], true) {
			c.errorf(decl.Pos(), "doc comment of %s should start with %q", names[0], names[0])
		}
		c.checkLinks(decl.Pos(), names[0], v.Doc)
		return
	}
	// No comment on the group: every exported spec needs its own.
	for _, spec := range decl.Specs {
		vs := spec.(*ast.ValueSpec)
		if !slices.ContainsFunc(vs.Names, func(n *ast.Ident) bool { return n.IsExported() }) {
			continue
		}
		if vs.Doc == nil && vs.Comment == nil {
			c.errorf(vs.Pos(), "%s has no doc comment (document it or its group)", vs.Names[0].Name)
		}
	}
}

// mention matches a plain-text mention of an identifier of another package,
// such as read.Engine or write.Engine.AddObject.
var mention = regexp.MustCompile(`\b([a-z]+)\.([A-Z]\w*)(?:\.([A-Z]\w*))?`)

// candidate matches bracketed text that would be a doc link if it resolved.
var candidate = regexp.MustCompile(`\[\*?([A-Za-z_][\w/.-]*)\]`)

// checkLinks parses text as pkg.go.dev does and reports doc links that do not
// resolve: links to identifiers that do not exist, links into non-public
// packages, and bracketed names left as plain text because nothing by that
// name is in scope.
func (c *checker) checkLinks(pos token.Pos, where, text string) {
	parsed := c.p.doc.Parser().Parse(text)
	var walk func(texts []comment.Text)
	walk = func(texts []comment.Text) {
		for _, x := range texts {
			switch x := x.(type) {
			case comment.Plain:
				c.checkPlain(pos, where, string(x))
			case *comment.Link:
				walk(x.Text)
			case *comment.DocLink:
				c.checkDocLink(pos, where, x)
			}
		}
	}
	for _, b := range parsed.Content {
		switch b := b.(type) {
		case *comment.Paragraph:
			walk(b.Text)
		case *comment.Heading:
			walk(b.Text)
		case *comment.List:
			for _, item := range b.Items {
				for _, ib := range item.Content {
					if para, ok := ib.(*comment.Paragraph); ok {
						walk(para.Text)
					}
				}
			}
		}
	}
}

func (c *checker) checkPlain(pos token.Pos, where, text string) {
	// A mention of pkg.Name, where pkg is the name of a public package of
	// the module, must name something that exists: it is how stale
	// comments are found.
	for _, m := range mention.FindAllStringSubmatch(text, -1) {
		var target *pkg
		for _, p := range c.byPath {
			if path.Base(p.importPath) == m[1] {
				target = p
			}
		}
		if target == nil || target.syms[m[2]] || (m[3] != "" && target.syms[m[2]+"."+m[3]]) {
			continue
		}
		c.errorf(pos, "%s: mentions %s, which package %s does not have", where, m[0], m[1])
	}
	for _, m := range candidate.FindAllStringSubmatchIndex(text, -1) {
		before, after := text[:m[0]], text[m[1]:]
		if before != "" {
			if r, _ := utf8.DecodeLastRuneInString(before); !unicode.IsPunct(r) && !unicode.IsSpace(r) {
				continue
			}
		}
		if after != "" {
			if r, _ := utf8.DecodeRuneInString(after); !unicode.IsPunct(r) && !unicode.IsSpace(r) {
				continue
			}
		}
		name := text[m[2]:m[3]]
		last := name[strings.LastIndex(name, ".")+1:]
		if last == "" || !unicode.IsUpper(rune(last[0])) {
			if !strings.Contains(name, "/") {
				continue // [lowercase] is not a doc link
			}
		}
		c.errorf(pos, "%s: doc link [%s] does not resolve (from package %s, a link to another package needs that package imported, or its full import path)", where, name, c.p.doc.Name)
	}
}

func (c *checker) checkDocLink(pos token.Pos, where string, l *comment.DocLink) {
	if l.ImportPath == "" || !strings.HasPrefix(l.ImportPath, modulePath) {
		return // this package (resolved by the parser) or the standard library
	}
	target, ok := c.byPath[l.ImportPath]
	if !ok {
		c.errorf(pos, "%s: doc link to %s, which is not a public package of the module", where, l.ImportPath)
		return
	}
	if l.Name == "" {
		return
	}
	sym := l.Name
	if l.Recv != "" {
		sym = l.Recv + "." + l.Name
	}
	if !target.syms[sym] {
		c.errorf(pos, "%s: doc link to %s.%s, which does not exist", where, path.Base(l.ImportPath), sym)
	}
}

// TestGuardFindsProblems runs the checks on testdata/bad, a package with one
// of each problem, to check that the guard reports them.
func TestGuardFindsProblems(t *testing.T) {
	byPath := map[string]*pkg{}
	for _, p := range loadPublicPackages(t) {
		byPath[p.importPath] = p
	}
	bp, err := build.ImportDir("testdata/bad", 0)
	if err != nil {
		t.Fatal(err)
	}
	p, err := parsePackage(bp, modulePath+"/internal/doccheck/testdata/bad")
	if err != nil {
		t.Fatal(err)
	}
	var got []string
	c := &checker{report: func(msg string) { got = append(got, msg) }, p: p, byPath: byPath}
	c.checkPackageComment()
	c.checkExamples()
	c.checkDecls()
	want := []string{
		"package comment has 2 lines",
		"second package comment",
		"no runnable example",
		"Undocumented has no doc comment",
		"doc comment of Misnamed should start with",
		"field Thing.Field has no comment",
		"method Iface.Do has no comment",
		"Loose has no doc comment (document it or its group)",
		"doc link [Missing] does not resolve",
		"doc link to schema.NoSuchType, which does not exist",
		"doc link to github.com/shadow-technologies/hollow-native/go/internal/keypath, which is not a public package",
		"mentions read.NoSuchEngine, which package read does not have",
	}
	for _, w := range want {
		found := false
		for _, g := range got {
			found = found || strings.Contains(g, w)
		}
		if !found {
			t.Errorf("guard did not report %q", w)
		}
	}
	if len(got) != len(want) {
		t.Errorf("guard reported %d problems, want %d", len(got), len(want))
	}
	if t.Failed() {
		t.Logf("the guard reported:\n%s", strings.Join(got, "\n"))
	}
}
