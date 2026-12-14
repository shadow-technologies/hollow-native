// SPDX-License-Identifier: Apache-2.0

package docsite

// The checks that keep the documentation site under docs/ honest: its code
// is this package's code, its program output is what this package's tests
// print, and its API links name identifiers that exist. See doc.go.

import (
	"bytes"
	"flag"
	"fmt"
	"go/ast"
	"go/parser"
	"go/token"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"testing"
	"unicode"

	"github.com/shadow-technologies/hollow-native/go/codegen"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

var update = flag.Bool("update", false, "rewrite testdata/output from what the examples print")

const (
	docsDir  = "../../../docs"
	apiLinks = "../../../docs/.includes/api-links.md"
	// API links point at the package's directory in the repository (the
	// module is not served by pkg.go.dev).
	repoTree = "https://github.com/shadow-technologies/hollow-native/tree/main/go"
)

// fence matches a fenced code block, indented or not (blocks inside
// admonitions and tabs are indented): its language, the rest of its info
// string, and its content.
var fence = regexp.MustCompile("(?ms)^[ \t]*```([\\w-]*)([^\n]*)\n(.*?)^[ \t]*```[ \t]*$")

type block struct {
	page, lang, info, text string
	// inLanguage is the language of the tab or admonition the block is in,
	// or "".
	inLanguage string
}

// docPages returns every page of the site, all Markdown under docs/ except
// in directories whose name starts with a dot (docs/.includes), by its path
// relative to docs/ with forward slashes (go/produce.md).
func docPages(t *testing.T) map[string]string {
	t.Helper()
	pages := map[string]string{}
	err := filepath.WalkDir(docsDir, func(path string, d os.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if d.IsDir() {
			if path != docsDir && strings.HasPrefix(d.Name(), ".") {
				return filepath.SkipDir
			}
			return nil
		}
		if filepath.Ext(path) != ".md" {
			return nil
		}
		rel, err := filepath.Rel(docsDir, path)
		if err != nil {
			return err
		}
		pages[filepath.ToSlash(rel)] = readFile(t, path)
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	if len(pages) == 0 {
		t.Fatalf("no pages found in %s", docsDir)
	}
	return pages
}

func blocks(t *testing.T) []block {
	t.Helper()
	var out []block
	for page, text := range docPages(t) {
		langs := lineLanguages(text)
		for _, m := range fence.FindAllStringSubmatchIndex(text, -1) {
			out = append(out, block{page: page, lang: text[m[2]:m[3]], info: text[m[4]:m[5]],
				text: text[m[6]:m[7]], inLanguage: langs[lineOf(text, m[0])]})
		}
	}
	return out
}

func readFile(t *testing.T, path string) string {
	t.Helper()
	data, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	return string(data)
}

// normalize drops blank lines and the indentation of the others.
func normalize(text string) string {
	var lines []string
	for _, l := range strings.Split(text, "\n") {
		if l = strings.TrimSpace(l); l != "" {
			lines = append(lines, l)
		}
	}
	return strings.Join(lines, "\n")
}

// title returns the title="..." of a block's info string.
func (b block) title() string {
	m := regexp.MustCompile(`title="([^"]*)"`).FindStringSubmatch(b.info)
	if m == nil {
		return ""
	}
	return m[1]
}

// sampleSources returns the normalized source files of a language's
// samples: every file with its extension under its samples directory,
// except in directories of outputs, test data and build products.
func sampleSources(t *testing.T, l language) []string {
	t.Helper()
	var sources []string
	err := filepath.WalkDir(l.samples, func(path string, d os.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if d.IsDir() {
			switch d.Name() {
			case "testdata", "output", "target":
				return filepath.SkipDir
			}
			return nil
		}
		if filepath.Ext(path) == l.ext {
			sources = append(sources, normalize(readFile(t, path)))
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	if len(sources) == 0 {
		t.Fatalf("%s: no %s files under %s", l.name, l.ext, l.samples)
	}
	return sources
}

// TestDocsCodeBlocksAreTested checks that every code block of each
// language is code of its samples (for Go this package and the quickstart
// program, which go test compiles and runs; for Rust the crate
// rust/hollow-docsite, which cargo test compiles and runs).
func TestDocsCodeBlocksAreTested(t *testing.T) {
	all := blocks(t)
	for _, l := range languages {
		sources := sampleSources(t, l)
		n := 0
		for _, b := range all {
			if b.lang != l.fence {
				continue
			}
			n++
			snippet := normalize(b.text)
			if snippet == "" {
				t.Errorf("%s: empty %s block", b.page, b.lang)
				continue
			}
			found := false
			for _, s := range sources {
				if strings.Contains(s, snippet) {
					found = true
					break
				}
			}
			if !found {
				t.Errorf("%s: %s block is not code of the %s samples (%s):\n%s", b.page, b.lang, l.name, l.samples, b.text)
			}
		}
		if n == 0 {
			t.Errorf("no %s blocks found in the docs", l.fence)
		}
	}
}

// blockLanguage returns the language a block is shown for: that of the
// page's section, or of the tab or admonition the block is in on a shared
// page, or nil for a block outside any.
func blockLanguage(b block) *language {
	name := sectionOf(b.page)
	if name == "" {
		name = b.inLanguage
	}
	for i := range languages {
		if languages[i].name == name {
			return &languages[i]
		}
	}
	return nil
}

// TestDocsOutputBlocksAreTested checks that every block titled "Output" is
// output a sample printed: a file the language's tests compare with what
// they print (for Go, testdata/output, compared by checkOutput; for Rust,
// rust/hollow-docsite/output). A block outside a language section, tab or
// admonition may be output of any language.
func TestDocsOutputBlocksAreTested(t *testing.T) {
	outputs := map[string][]string{}
	for _, l := range languages {
		files, err := filepath.Glob(filepath.Join(l.outputs, "*.txt"))
		if err != nil {
			t.Fatal(err)
		}
		if len(files) == 0 {
			t.Errorf("%s: no recorded outputs in %s", l.name, l.outputs)
		}
		for _, f := range files {
			outputs[l.name] = append(outputs[l.name], normalize(readFile(t, f)))
		}
	}
	for _, b := range blocks(t) {
		if b.title() != "Output" {
			continue
		}
		var candidates []string
		where := "any language's recorded outputs"
		if l := blockLanguage(b); l != nil {
			candidates = outputs[l.name]
			where = l.outputs
		} else {
			for _, l := range languages {
				candidates = append(candidates, outputs[l.name]...)
			}
		}
		found := false
		for _, o := range candidates {
			if strings.Contains(o, normalize(b.text)) {
				found = true
				break
			}
		}
		if !found {
			t.Errorf("%s: output block is not output of a sample (%s):\n%s", b.page, where, b.text)
		}
	}
}

// TestDocsSchemaBlocksAreFiles checks that every block titled "<name>.hollow"
// is part of that schema file of the samples it is shown for (this
// package's for Go, rust/hollow-docsite's for Rust; on a shared page
// outside a language tab, of either).
func TestDocsSchemaBlocksAreFiles(t *testing.T) {
	for _, b := range blocks(t) {
		name := b.title()
		if !strings.HasSuffix(name, ".hollow") {
			continue
		}
		dirs := []string{}
		if l := blockLanguage(b); l != nil {
			dirs = append(dirs, l.samples)
		} else {
			for _, l := range languages {
				dirs = append(dirs, l.samples)
			}
		}
		found := false
		for _, dir := range dirs {
			data, err := os.ReadFile(filepath.Join(dir, name))
			if err == nil && strings.Contains(normalize(string(data)), normalize(b.text)) {
				found = true
				break
			}
		}
		if !found {
			t.Errorf("%s: schema block is not part of %s in %v:\n%s", b.page, name, dirs, b.text)
		}
	}
}

// checkOutput compares what an example printed with its golden file, which
// the docs quote. go test -run ... -update rewrites the file.
func checkOutput(t *testing.T, name, got string) {
	t.Helper()
	path := filepath.Join("testdata", "output", name+".txt")
	if *update {
		if err := os.WriteFile(path, []byte(got), 0o644); err != nil {
			t.Fatal(err)
		}
		return
	}
	want, err := os.ReadFile(path)
	if err != nil {
		t.Fatalf("%v (run the test with -update to create it)", err)
	}
	if got != string(want) {
		t.Errorf("output of %s changed; got:\n%s\nwant:\n%s", name, got, want)
	}
}

var (
	linkDef = regexp.MustCompile(`(?m)^\[([^\]]+)\]:\s*(\S+)`)
	linkUse = regexp.MustCompile(`\]\[([^\]]+)\]`)
	pkgURL  = regexp.MustCompile(`^` + regexp.QuoteMeta(repoTree) + `/([a-z0-9/_-]+)$`)
)

// packages maps the package names API links use to their paths in the
// module.
var packages = map[string]string{
	"api": "api", "blob": "blob", "checksum": "checksum", "codegen": "codegen",
	"consumer": "consumer", "diff": "diff", "history": "history", "hollowtest": "hollowtest", "index": "index",
	"producer": "producer", "validation": "producer/validation", "query": "query",
	"read": "read", "schema": "schema", "stringifier": "stringifier",
	"traverse": "traverse", "write": "write",
}

// TestDocsAPILinks checks the site's API reference links: each one a page
// uses ([`read.Engine`][read.Engine], [`ReadState`][hollow_native::read::ReadState])
// is defined in api-links.md, which -update regenerates. A Go link points
// at the directory of an existing package and names (in its label) an
// exported identifier of that package. A Rust link points at the item's
// page on docs.rs, of the kind the crate's sources declare it as, and
// rust/hollow-docsite/src/api_links.rs, which -update regenerates too, is
// what the links generate: that crate compiles only when every linked item
// exists, and its documentation builds (RUSTDOCFLAGS="-D warnings" cargo
// doc) only when every linked method and variant does.
func TestDocsAPILinks(t *testing.T) {
	used := map[string]bool{}
	for page, text := range docPages(t) {
		text = fence.ReplaceAllString(text, "")
		for _, m := range linkUse.FindAllStringSubmatch(text, -1) {
			if linkLanguage(m[1]).linkPrefix == "" {
				pkg, _, _ := strings.Cut(m[1], ".")
				if _, ok := packages[pkg]; !ok {
					t.Errorf("%s: link [%s] does not start with a package name or %s", page, m[1], rustLinkPrefix)
					continue
				}
			}
			used[m[1]] = true
		}
	}
	if *update {
		labels := make([]string, 0, len(used))
		for l := range used {
			labels = append(labels, l)
		}
		slices.Sort(labels)
		var b strings.Builder
		b.WriteString("<!-- API reference links, appended to every page (pymdownx.snippets).\n" +
			"     Generated: go test ./internal/docsite -run TestDocsAPILinks -update -->\n\n")
		var rust []string
		for _, l := range labels {
			if linkLanguage(l).linkPrefix != "" {
				rust = append(rust, l)
				continue
			}
			pkg, _, _ := strings.Cut(l, ".")
			fmt.Fprintf(&b, "[%s]: %s/%s\n", l, repoTree, packages[pkg])
		}
		if len(rust) > 0 {
			b.WriteString("\n")
		}
		for _, l := range rust {
			url, err := rustLinkURL(l)
			if err != nil {
				t.Errorf("link [%s]: %v", l, err)
				continue
			}
			fmt.Fprintf(&b, "[%s]: %s\n", l, url)
		}
		if err := os.WriteFile(apiLinks, []byte(b.String()), 0o644); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(rustLinkCheck, []byte(rustLinkCheckSource(rust)), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	// Markdown matches link labels case-insensitively.
	defs, lower := map[string]string{}, map[string]bool{}
	for _, m := range linkDef.FindAllStringSubmatch(readFile(t, apiLinks), -1) {
		if lower[strings.ToLower(m[1])] {
			t.Errorf("api-links.md: %q defined twice", m[1])
		}
		lower[strings.ToLower(m[1])] = true
		defs[m[1]] = m[2]
	}
	for l := range used {
		if _, ok := defs[l]; !ok {
			t.Errorf("link [%s] is not defined in docs/.includes/api-links.md (run this test with -update)", l)
		}
	}
	idents := map[string]map[string]bool{}
	var rust []string
	for label, url := range defs {
		if linkLanguage(label).linkPrefix != "" {
			rust = append(rust, label)
			want, err := rustLinkURL(label)
			if err != nil {
				t.Errorf("api-links.md: [%s]: %v", label, err)
			} else if url != want {
				t.Errorf("api-links.md: [%s] points at %s, not %s (run this test with -update)", label, url, want)
			}
			continue
		}
		m := pkgURL.FindStringSubmatch(url)
		pkg, ident, _ := strings.Cut(label, ".")
		if m == nil || m[1] != packages[pkg] {
			t.Errorf("api-links.md: [%s] does not point at the directory of package %s: %s", label, pkg, url)
			continue
		}
		if idents[pkg] == nil {
			idents[pkg] = exportedIdents(t, filepath.Join("../..", packages[pkg]))
		}
		if ident != "" && !idents[pkg][ident] {
			t.Errorf("api-links.md: [%s]: package %s has no exported %s", label, pkg, ident)
		}
	}
	slices.Sort(rust)
	if got := readFile(t, rustLinkCheck); got != rustLinkCheckSource(rust) {
		t.Errorf("%s is not what the Rust links of api-links.md generate (run this test with -update)", rustLinkCheck)
	}
}

const (
	// rustLinkPrefix starts the label of every Rust API link: the item's
	// full path, [`ReadState`][hollow_native::read::ReadState].
	rustLinkPrefix = "hollow_native::"
	// docsRS is where Rust API links point: the crate's documentation on
	// docs.rs, at its latest release.
	docsRS = "https://docs.rs/hollow-native/latest/hollow_native"
	// rustSources is the source directory of the crate hollow-native.
	rustSources = "../../../rust/hollow-native/src"
	// rustLinkCheck names every linked Rust item, for the compiler and
	// rustdoc to check.
	rustLinkCheck = rustSamples + "/src/api_links.rs"
)

// rustModules maps each public module of the crate hollow-native to its
// source, relative to rustSources: a directory (its .rs files, outside the
// directories of its public submodules and of tests) or the file that
// declares the module inline.
var rustModules = map[string]string{
	"": "lib.rs", "blob": "blob", "blob::header_tags": "blob/mod.rs", "codegen": "codegen",
	"consumer": "consumer", "diff": "diff.rs", "history": "history", "index": "index", "model": "model", "model::mode": "model/mod.rs",
	"producer": "producer", "producer::validation": "producer/validation", "read": "read",
	"schema": "schema", "stringifier": "stringifier", "write": "write",
}

// rustModuleSource returns the source text of a module of hollow-native.
func rustModuleSource(module string) (string, error) {
	rel := rustModules[module]
	root := filepath.Join(rustSources, filepath.FromSlash(rel))
	if strings.HasSuffix(rel, ".rs") {
		data, err := os.ReadFile(root)
		return string(data), err
	}
	var text strings.Builder
	err := filepath.WalkDir(root, func(path string, d os.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if d.IsDir() {
			sub, _ := filepath.Rel(rustSources, path)
			if d.Name() == "tests" || d.Name() == "testdata" {
				return filepath.SkipDir
			}
			for m, dir := range rustModules {
				if m != module && path != root && filepath.ToSlash(sub) == dir {
					return filepath.SkipDir
				}
			}
			return nil
		}
		if filepath.Ext(path) == ".rs" && d.Name() != "tests.rs" {
			data, err := os.ReadFile(path)
			if err != nil {
				return err
			}
			text.Write(data)
			text.WriteString("\n")
		}
		return nil
	})
	return text.String(), err
}

var rustItemKinds = map[string]string{
	"struct": "struct", "enum": "enum", "trait": "trait", "type": "type",
	"const": "constant", "static": "static", "fn": "fn",
}

// splitRustLink splits a Rust link's label into the longest module path it
// starts with and the rest: an item, and a member of the item.
func splitRustLink(label string) (module string, rest []string) {
	segs := strings.Split(strings.TrimPrefix(label, rustLinkPrefix), "::")
	i := 0
	for ; i < len(segs); i++ {
		next := strings.Join(segs[:i+1], "::")
		if _, ok := rustModules[next]; !ok {
			break
		}
		module = next
	}
	return module, segs[i:]
}

// rustLinkURL returns the docs.rs address of a Rust API link's item: a
// module, an item of a module, or a method or variant of an item, of the
// kind the crate's sources declare it as.
func rustLinkURL(label string) (string, error) {
	module, rest := splitRustLink(label)
	base := docsRS
	if module != "" {
		base += "/" + strings.ReplaceAll(module, "::", "/")
	}
	if len(rest) == 0 {
		return base + "/index.html", nil
	}
	if len(rest) > 2 {
		return "", fmt.Errorf("%s is not a module, an item or a member of an item", label)
	}
	source, err := rustModuleSource(module)
	if err != nil {
		return "", err
	}
	name := rest[0]
	kind := ""
	if module == "" && regexp.MustCompile(`(?m)^pub use hollow_native_derive::`+regexp.QuoteMeta(name)+`;`).MatchString(source) {
		kind = "derive"
	}
	decl := regexp.MustCompile(`(?m)^\s*pub (struct|enum|trait|type|const|static|(?:const )?fn) ` + regexp.QuoteMeta(name) + `\b`)
	for _, m := range decl.FindAllStringSubmatch(source, -1) {
		k := rustItemKinds[strings.TrimPrefix(m[1], "const ")]
		if kind != "" && kind != k {
			return "", fmt.Errorf("module %q declares %s as a %s and a %s", module, name, kind, k)
		}
		kind = k
	}
	if kind == "" {
		return "", fmt.Errorf("module %q (rust/hollow-native/src/%s) declares no public %s", module, rustModules[module], name)
	}
	url := base + "/" + kind + "." + name + ".html"
	if len(rest) == 1 {
		return url, nil
	}
	member := rest[1]
	switch {
	case kind == "enum" && member != "" && unicode.IsUpper(rune(member[0])):
		if !regexp.MustCompile(`(?m)^\s*` + regexp.QuoteMeta(member) + `\b`).MatchString(source) {
			return "", fmt.Errorf("enum %s of module %q has no variant %s", name, module, member)
		}
		return url + "#variant." + member, nil
	case kind == "trait":
		body := traitBody(source, name)
		m := regexp.MustCompile(`\bfn ` + regexp.QuoteMeta(member) + `\b[^;{]*([;{])`).FindStringSubmatch(body)
		if m == nil {
			return "", fmt.Errorf("trait %s of module %q has no method %s", name, module, member)
		}
		if m[1] == ";" {
			return url + "#tymethod." + member, nil
		}
		return url + "#method." + member, nil
	}
	if !regexp.MustCompile(`\bfn ` + regexp.QuoteMeta(member) + `\b`).MatchString(source) {
		return "", fmt.Errorf("module %q has no method %s", module, member)
	}
	return url + "#method." + member, nil
}

// traitBody returns the declaration of a public trait, up to the closing
// brace at the start of a line.
func traitBody(source, name string) string {
	loc := regexp.MustCompile(`(?m)^pub trait ` + regexp.QuoteMeta(name) + `\b`).FindStringIndex(source)
	if loc == nil {
		return ""
	}
	body := source[loc[0]:]
	if end := strings.Index(body, "\n}"); end >= 0 {
		body = body[:end]
	}
	return body
}

// rustLinkCheckSource returns rust/hollow-docsite/src/api_links.rs for
// the Rust links of the site, sorted: a use item for each linked module or
// item (and for the item of each linked member), which the compiler
// resolves, and every link in the module's documentation, which rustdoc
// resolves.
func rustLinkCheckSource(labels []string) string {
	var b strings.Builder
	b.WriteString(`// SPDX-License-Identifier: Apache-2.0

//! The items of ` + "`hollow-native`" + ` that the documentation site links to on
//! docs.rs, generated from ` + "`docs/.includes/api-links.md`" + ` by
//! ` + "`go test ./internal/docsite -run TestDocsAPILinks -update`" + ` (from ` + "`go/`" + `):
//! do not edit. This crate compiles only when every linked item exists (the
//! ` + "`use`" + ` items below), and its documentation builds with
//! ` + "`RUSTDOCFLAGS=\"-D warnings\"`" + ` only when every linked method and variant
//! exists too (the links below).
`)
	if len(labels) > 0 {
		b.WriteString("//!\n")
	}
	var uses []string
	for _, l := range labels {
		fmt.Fprintf(&b, "//! - [`%s`]\n", l)
		if module, rest := splitRustLink(l); len(rest) == 2 {
			l = rustLinkPrefix + strings.TrimPrefix(module+"::"+rest[0], "::")
		}
		if !slices.Contains(uses, l) {
			uses = append(uses, l)
		}
	}
	b.WriteString("\n#![allow(unused_imports)]\n")
	if len(uses) > 0 {
		b.WriteString("\n")
	}
	for _, u := range uses {
		fmt.Fprintf(&b, "use %s as _;\n", u)
	}
	return b.String()
}

// exportedIdents returns the exported top-level identifiers of the package
// in dir, and its exported methods as Type.Method.
func exportedIdents(t *testing.T, dir string) map[string]bool {
	t.Helper()
	fset := token.NewFileSet()
	pkgs, err := parser.ParseDir(fset, dir, func(fi os.FileInfo) bool {
		return !strings.HasSuffix(fi.Name(), "_test.go")
	}, 0)
	if err != nil || len(pkgs) == 0 {
		t.Errorf("parse package %s: %v", dir, err)
		return nil
	}
	out := map[string]bool{}
	for _, p := range pkgs {
		for _, f := range p.Files {
			for _, decl := range f.Decls {
				switch d := decl.(type) {
				case *ast.FuncDecl:
					if !d.Name.IsExported() {
						continue
					}
					if d.Recv == nil {
						out[d.Name.Name] = true
						continue
					}
					recv := d.Recv.List[0].Type
					for {
						switch r := recv.(type) {
						case *ast.StarExpr:
							recv = r.X
							continue
						case *ast.IndexExpr:
							recv = r.X
							continue
						case *ast.IndexListExpr:
							recv = r.X
							continue
						}
						break
					}
					if id, ok := recv.(*ast.Ident); ok {
						out[id.Name+"."+d.Name.Name] = true
					}
				case *ast.GenDecl:
					for _, spec := range d.Specs {
						switch s := spec.(type) {
						case *ast.TypeSpec:
							if s.Name.IsExported() {
								out[s.Name.Name] = true
							}
						case *ast.ValueSpec:
							for _, n := range s.Names {
								if n.IsExported() {
									out[n.Name] = true
								}
							}
						}
					}
				}
			}
		}
	}
	return out
}

// TestGeneratedAPIIsCurrent checks that movie.hollow is the schema the
// Movie struct maps to, and movieapi what hollow-codegen generates from it.
func TestGeneratedAPIIsCurrent(t *testing.T) {
	schemas, err := write.StructSchemas(Movie{})
	if err != nil {
		t.Fatal(err)
	}
	var text []string
	for _, s := range schemas {
		text = append(text, s.String())
	}
	file := readFile(t, "movie.hollow")
	if got := strings.Join(text, "\n\n") + "\n"; got != file {
		t.Errorf("movie.hollow is not the schema of Movie; it should read:\n%s", got)
	}
	parsed, err := schema.ParseAll(file)
	if err != nil {
		t.Fatal(err)
	}
	want, err := codegen.Generate(parsed, codegen.Config{Package: "movieapi", APIName: "MovieAPI"})
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal([]byte(readFile(t, "movieapi/api_gen.go")), want) {
		t.Error("movieapi/api_gen.go is stale; run go generate ./internal/docsite")
	}
}

// rustReadmes are the READMEs whose Rust blocks must be code of the Rust
// samples: the crates' pages on crates.io, and the repository's.
var rustReadmes = []string{
	"../../../README.md",
	"../../../rust/hollow-native/README.md",
	"../../../rust/hollow-native-derive/README.md",
}

// TestReadmeRustBlocksAreTested checks that every Rust block of the
// READMEs is code of rust/hollow-docsite, which cargo test compiles and
// runs, as the site's Rust blocks are.
func TestReadmeRustBlocksAreTested(t *testing.T) {
	var rust language
	for _, l := range languages {
		if l.name == "Rust" {
			rust = l
		}
	}
	sources := sampleSources(t, rust)
	n := 0
	for _, path := range rustReadmes {
		for _, m := range fence.FindAllStringSubmatch(readFile(t, path), -1) {
			if m[1] != rust.fence {
				continue
			}
			n++
			snippet := normalize(m[3])
			found := false
			for _, s := range sources {
				if strings.Contains(s, snippet) {
					found = true
					break
				}
			}
			if !found {
				t.Errorf("%s: rust block is not code of the Rust samples (%s):\n%s", path, rust.samples, m[3])
			}
		}
	}
	if n == 0 {
		t.Error("no rust blocks found in the READMEs")
	}
}
