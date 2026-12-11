// SPDX-License-Identifier: Apache-2.0

package docsite

// The checks that keep the site's structure honest: shared pages carry no
// language-specific code outside a language tab or box, and each language
// section has exactly the pages the documentation blueprint lists, in its
// order, each linking to the shared pages the blueprint requires. See
// docs/project/blueprint.md.

import (
	"path"
	"regexp"
	"slices"
	"strings"
	"testing"
)

const (
	blueprintPage = "project/blueprint.md"
	mkdocsFile    = "../../../mkdocs.yml"
)

// language is an implementation whose code may appear on the site: its
// section (docs/<dir>/), its tab label (=== "Go"), its admonition type
// (!!! go "In Go"), the fence of its code blocks (```go), and where its
// samples live. Every block of its fence must appear in a source file
// (ext) under samples, every block titled Output shown for it in a file
// under outputs, and every block titled <name>.hollow in that file under
// samples. API links whose label starts with linkPrefix are its own; the
// language with an empty prefix owns the others. Paths are relative to
// this package.
type language struct {
	name, dir, tab, admonition, fence string
	samples, ext, outputs, linkPrefix string
}

// languages are the implementations documented on the site, in the order
// of their sections. Go's samples are this package and the quickstart
// program; Rust's are the crate rust/hollow-docsite, which cargo test
// compiles and runs.
var languages = []language{
	{name: "Go", dir: "go/", tab: "Go", admonition: "go", fence: "go",
		samples: ".", ext: ".go", outputs: "testdata/output"},
	{name: "Rust", dir: "rust/", tab: "Rust", admonition: "rust", fence: "rust",
		samples: rustSamples, ext: ".rs", outputs: rustSamples + "/output", linkPrefix: rustLinkPrefix},
}

// rustSamples is the crate that holds the Rust samples.
const rustSamples = "../../../rust/hollow-docsite"

// linkLanguage returns the language an API link label belongs to.
func linkLanguage(label string) language {
	for _, l := range languages {
		if l.linkPrefix != "" && strings.HasPrefix(label, l.linkPrefix) {
			return l
		}
	}
	return languages[0]
}

var (
	// opener matches the first line of a block that the following indented
	// lines belong to: a content tab or an admonition (collapsible or not).
	opener  = regexp.MustCompile(`^(\s*)(?:=== "([^"]*)"|(?:!!!|\?\?\?\+?) ([\w-]+))`)
	mdLink  = regexp.MustCompile(`\]\(([^)\s]+)\)`)
	navPage = regexp.MustCompile(`(?m)^\s*-\s*(?:[^\n:]+:\s*)?([\w./-]+\.md)\s*$`)
)

func indentOf(line string) int {
	n := 0
	for _, r := range line {
		switch r {
		case ' ':
			n++
		case '\t':
			n += 4
		default:
			return n
		}
	}
	return n
}

// lineLanguages returns, for each line of a page, the name of the language
// whose tab or admonition the line is in, or "" for a line outside any.
func lineLanguages(text string) []string {
	type open struct {
		indent int
		lang   string
	}
	var stack []open
	lines := strings.Split(text, "\n")
	out := make([]string, len(lines))
	for i, line := range lines {
		blank := strings.TrimSpace(line) == ""
		indent := indentOf(line)
		if !blank {
			for len(stack) > 0 && stack[len(stack)-1].indent >= indent {
				stack = stack[:len(stack)-1]
			}
		}
		for j := len(stack) - 1; j >= 0; j-- {
			if stack[j].lang != "" {
				out[i] = stack[j].lang
				break
			}
		}
		if blank {
			continue
		}
		if m := opener.FindStringSubmatch(line); m != nil {
			lang := ""
			for _, l := range languages {
				if m[2] == l.tab || m[3] == l.admonition {
					lang = l.name
				}
			}
			stack = append(stack, open{indent: indent, lang: lang})
		}
	}
	return out
}

func lineOf(text string, offset int) int {
	return strings.Count(text[:offset], "\n")
}

// blankFences replaces the content of every fenced block with as many
// newlines, so that line numbers are kept and nothing inside a block is
// taken for a link.
func blankFences(text string) string {
	return fence.ReplaceAllStringFunc(text, func(block string) string {
		return strings.Repeat("\n", strings.Count(block, "\n"))
	})
}

func sectionOf(page string) string {
	for _, l := range languages {
		if strings.HasPrefix(page, l.dir) {
			return l.name
		}
	}
	return ""
}

// TestDocsSharedPagesAreLanguageNeutral checks that code blocks of a
// language, and its API links, appear only in that language's section or,
// on a shared page, inside a tab or an admonition of that language, and
// that every shared page with language tabs has as many tabs for each
// language.
func TestDocsSharedPagesAreLanguageNeutral(t *testing.T) {
	for page, text := range docPages(t) {
		section := sectionOf(page)
		langs := lineLanguages(text)
		for _, m := range fence.FindAllStringSubmatchIndex(text, -1) {
			lang := text[m[2]:m[3]]
			line := lineOf(text, m[0])
			for _, l := range languages {
				if lang != l.fence || section == l.name || langs[line] == l.name {
					continue
				}
				t.Errorf("%s:%d: a %s block outside the %s section must be in a %q tab or a %q admonition",
					page, line+1, lang, l.name, l.tab, l.admonition)
			}
		}
		body := blankFences(text)
		for _, m := range linkUse.FindAllStringSubmatchIndex(body, -1) {
			label := body[m[2]:m[3]]
			l := linkLanguage(label)
			line := lineOf(body, m[0])
			if section != l.name && langs[line] != l.name {
				t.Errorf("%s:%d: %s API link [%s] outside the %s section must be in a %q tab or a %q admonition",
					page, line+1, l.name, label, l.name, l.tab, l.admonition)
			}
		}
		if section == "" {
			counts := map[string]int{}
			for _, line := range strings.Split(text, "\n") {
				if m := opener.FindStringSubmatch(line); m != nil && m[2] != "" {
					counts[m[2]]++
				}
			}
			for _, l := range languages {
				if counts[l.tab] != counts[languages[0].tab] {
					t.Errorf("%s: %d %q tabs but %d %q tabs; every language tab set lists every language",
						page, counts[l.tab], l.tab, counts[languages[0].tab], languages[0].tab)
				}
			}
		}
	}
}

type blueprintRow struct {
	file     string   // the page's file name within a language section
	requires []string // shared pages it must link to, relative to docs/
}

// blueprint reads the page table of the documentation blueprint, between
// the markers <!-- blueprint:pages --> and <!-- /blueprint:pages -->: one row
// per page, its file name in backquotes in the first column, and in the last
// column links to the shared pages the page must link to.
func blueprint(t *testing.T, pages map[string]string) []blueprintRow {
	t.Helper()
	text, ok := pages[blueprintPage]
	if !ok {
		t.Fatalf("%s is missing", blueprintPage)
	}
	_, rest, ok1 := strings.Cut(text, "<!-- blueprint:pages -->")
	table, _, ok2 := strings.Cut(rest, "<!-- /blueprint:pages -->")
	if !ok1 || !ok2 {
		t.Fatalf("%s: no <!-- blueprint:pages --> ... <!-- /blueprint:pages --> section", blueprintPage)
	}
	file := regexp.MustCompile("^`([\\w-]+\\.md)`$")
	var rows []blueprintRow
	for _, line := range strings.Split(table, "\n") {
		cells := strings.Split(strings.Trim(strings.TrimSpace(line), "|"), "|")
		if len(cells) < 2 {
			continue
		}
		m := file.FindStringSubmatch(strings.TrimSpace(cells[0]))
		if m == nil {
			continue
		}
		row := blueprintRow{file: m[1]}
		for _, l := range mdLink.FindAllStringSubmatch(cells[len(cells)-1], -1) {
			target, _, _ := strings.Cut(l[1], "#")
			row.requires = append(row.requires, path.Join(path.Dir(blueprintPage), target))
		}
		rows = append(rows, row)
	}
	if len(rows) == 0 {
		t.Fatalf("%s: the page table has no rows", blueprintPage)
	}
	return rows
}

// linkedPages returns the pages, relative to docs/, that a page links to.
func linkedPages(page, text string) map[string]bool {
	out := map[string]bool{}
	for _, m := range mdLink.FindAllStringSubmatch(blankFences(text), -1) {
		target, _, _ := strings.Cut(m[1], "#")
		if target == "" || strings.Contains(target, "://") {
			continue
		}
		out[path.Join(path.Dir(page), target)] = true
	}
	return out
}

// TestDocsLanguageSectionsFollowBlueprint checks that each language section
// has exactly the pages of the blueprint, that each page links to the shared
// pages the blueprint lists for it, and that the navigation in mkdocs.yml
// lists the pages in the blueprint's order.
func TestDocsLanguageSectionsFollowBlueprint(t *testing.T) {
	pages := docPages(t)
	rows := blueprint(t, pages)
	nav := readFile(t, mkdocsFile)
	for _, l := range languages {
		var want, have []string
		for _, r := range rows {
			want = append(want, l.dir+r.file)
		}
		for page := range pages {
			if strings.HasPrefix(page, l.dir) && !strings.Contains(strings.TrimPrefix(page, l.dir), "/") {
				have = append(have, page)
			}
		}
		for _, p := range want {
			if !slices.Contains(have, p) {
				t.Errorf("%s: the blueprint lists %s, which does not exist", l.name, p)
			}
		}
		for _, p := range have {
			if !slices.Contains(want, p) {
				t.Errorf("%s: %s is not a page of the blueprint (%s)", l.name, p, blueprintPage)
			}
		}
		for _, r := range rows {
			page := l.dir + r.file
			text, ok := pages[page]
			if !ok {
				continue
			}
			links := linkedPages(page, text)
			for _, req := range r.requires {
				if _, ok := pages[req]; !ok {
					t.Errorf("%s: the blueprint requires a link from %s to %s, which does not exist", blueprintPage, r.file, req)
					continue
				}
				if !links[req] {
					t.Errorf("%s: does not link to %s, which the blueprint requires", page, req)
				}
			}
		}
		var listed []string
		for _, m := range navPage.FindAllStringSubmatch(nav, -1) {
			if strings.HasPrefix(m[1], l.dir) {
				listed = append(listed, m[1])
			}
		}
		if !slices.Equal(listed, want) {
			t.Errorf("mkdocs.yml lists the %s section as\n%v\nbut the blueprint's order is\n%v", l.name, listed, want)
		}
	}
}

// navSection returns the nav: block of mkdocs.yml, up to the next top-level
// key.
func navSection(t *testing.T, config string) string {
	t.Helper()
	_, rest, ok := strings.Cut(config, "\nnav:\n")
	if !ok {
		t.Fatalf("%s: no nav: section", mkdocsFile)
	}
	if i := regexp.MustCompile(`(?m)^\S`).FindStringIndex(rest); i != nil {
		rest = rest[:i[0]]
	}
	return rest
}

var redirectEntry = regexp.MustCompile(`(?m)^\s+([\w./-]+\.md):\s*([\w./-]+\.md)(#[\w-]+)?\s*$`)

// TestDocsEveryPageIsInNavigation checks what a strict MkDocs build used to
// and Zensical does not: every page under docs/ is listed in the nav of
// mkdocs.yml, so none is reachable only by its address, and every page the
// nav lists exists. It also checks the redirects: each old path is no
// longer a page, and each new path is one.
func TestDocsEveryPageIsInNavigation(t *testing.T) {
	pages := docPages(t)
	config := readFile(t, mkdocsFile)
	listed := map[string]bool{}
	for _, m := range navPage.FindAllStringSubmatch(navSection(t, config), -1) {
		if listed[m[1]] {
			t.Errorf("mkdocs.yml: nav lists %s twice", m[1])
		}
		listed[m[1]] = true
		if _, ok := pages[m[1]]; !ok {
			t.Errorf("mkdocs.yml: nav lists %s, which does not exist", m[1])
		}
	}
	for page := range pages {
		if !listed[page] {
			t.Errorf("docs/%s is not in the nav of mkdocs.yml", page)
		}
	}
	_, redirects, ok := strings.Cut(config, "redirect_maps:")
	if !ok {
		t.Fatalf("mkdocs.yml: no redirect_maps")
	}
	n := 0
	for _, m := range redirectEntry.FindAllStringSubmatch(redirects, -1) {
		n++
		if _, ok := pages[m[1]]; ok {
			t.Errorf("mkdocs.yml: redirect from %s, which is a page", m[1])
		}
		if _, ok := pages[m[2]]; !ok {
			t.Errorf("mkdocs.yml: redirect from %s to %s, which does not exist", m[1], m[2])
		}
	}
	if n == 0 {
		t.Errorf("mkdocs.yml: no redirects found under redirect_maps")
	}
}
