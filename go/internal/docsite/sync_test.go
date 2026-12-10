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
		for _, m := range fence.FindAllStringSubmatch(text, -1) {
			out = append(out, block{page: page, lang: m[1], info: m[2], text: m[3]})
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

// TestDocsGoBlocksAreTested checks that every Go block of the site is code of
// this package (or of the quickstart program), which go test compiles and the
// examples' tests run.
func TestDocsGoBlocksAreTested(t *testing.T) {
	files, err := filepath.Glob("*.go")
	if err != nil {
		t.Fatal(err)
	}
	programs, err := filepath.Glob("quickstart/*.go")
	if err != nil {
		t.Fatal(err)
	}
	files = append(files, programs...)
	var sources []string
	for _, f := range files {
		sources = append(sources, normalize(readFile(t, f)))
	}
	n := 0
	for _, b := range blocks(t) {
		if b.lang != "go" {
			continue
		}
		n++
		snippet := normalize(b.text)
		if snippet == "" {
			t.Errorf("%s: empty go block", b.page)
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
			t.Errorf("%s: go block is not code of package docsite or the quickstart program:\n%s", b.page, b.text)
		}
	}
	if n == 0 {
		t.Fatal("no go blocks found in the docs")
	}
}

// TestDocsOutputBlocksAreTested checks that every block titled "Output" is
// output an example printed (testdata/output, compared by checkOutput).
func TestDocsOutputBlocksAreTested(t *testing.T) {
	files, err := filepath.Glob("testdata/output/*.txt")
	if err != nil {
		t.Fatal(err)
	}
	var outputs []string
	for _, f := range files {
		outputs = append(outputs, normalize(readFile(t, f)))
	}
	for _, b := range blocks(t) {
		if b.title() != "Output" {
			continue
		}
		found := false
		for _, o := range outputs {
			if strings.Contains(o, normalize(b.text)) {
				found = true
				break
			}
		}
		if !found {
			t.Errorf("%s: output block is not output of an example (testdata/output):\n%s", b.page, b.text)
		}
	}
}

// TestDocsSchemaBlocksAreFiles checks that every block titled "<name>.hollow"
// is part of that schema file of this package.
func TestDocsSchemaBlocksAreFiles(t *testing.T) {
	for _, b := range blocks(t) {
		name := b.title()
		if !strings.HasSuffix(name, ".hollow") {
			continue
		}
		file := normalize(readFile(t, name))
		if !strings.Contains(file, normalize(b.text)) {
			t.Errorf("%s: schema block is not part of %s:\n%s", b.page, name, b.text)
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
// uses ([`read.Engine`][read.Engine]) is defined in api-links.md, which
// -update regenerates, points at the directory of an existing package, and
// names (in its label) an exported identifier of that package.
func TestDocsAPILinks(t *testing.T) {
	used := map[string]bool{}
	for page, text := range docPages(t) {
		text = fence.ReplaceAllString(text, "")
		for _, m := range linkUse.FindAllStringSubmatch(text, -1) {
			pkg, _, _ := strings.Cut(m[1], ".")
			if _, ok := packages[pkg]; !ok {
				t.Errorf("%s: link [%s] does not start with a package name", page, m[1])
				continue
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
		for _, l := range labels {
			pkg, _, _ := strings.Cut(l, ".")
			fmt.Fprintf(&b, "[%s]: %s/%s\n", l, repoTree, packages[pkg])
		}
		if err := os.WriteFile(apiLinks, []byte(b.String()), 0o644); err != nil {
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
	for label, url := range defs {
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
