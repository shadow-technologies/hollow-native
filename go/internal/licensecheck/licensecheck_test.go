// SPDX-License-Identifier: Apache-2.0

package licensecheck_test

import (
	"bufio"
	"bytes"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"testing"
)

const (
	header = "// SPDX-License-Identifier: Apache-2.0"
	// tomlHeader is the first line of every Cargo manifest.
	tomlHeader = "# SPDX-License-Identifier: Apache-2.0"
	repoRoot   = "../../.."
)

// exempt lists files, relative to the repository root, that need no header.
var exempt = map[string]string{
	"go/internal/docsite/movieapi/api_gen.go": "the documentation's sample of hollow-codegen's default output",
}

// sources are the directories, relative to the repository root, whose source
// files must carry the header, with the extension of those files (or, with
// name set, their exact file name instead). Each file starts with header;
// blank requires a blank line after it, which keeps the line out of a doc
// comment that follows.
var sources = []struct {
	dir, ext, name string
	header         string
	blank          bool
}{
	{dir: "go", ext: ".go", header: header, blank: true},
	{dir: "parity/java", ext: ".java", header: header, blank: true},
	{dir: "tools/java-fixtures", ext: ".java", header: header, blank: true},
	{dir: "rust", ext: ".rs", header: header, blank: true},
	{dir: "rust", name: "Cargo.toml", header: tomlHeader},
}

// buildDirs are directory names that hold build outputs, not sources:
// build (the Java builds, parity/build) and target (Cargo).
var buildDirs = map[string]bool{"build": true, "target": true}

func TestSourcesHaveSPDXHeader(t *testing.T) {
	for _, src := range sources {
		checked := 0
		root := filepath.Join(repoRoot, src.dir)
		err := filepath.WalkDir(root, func(path string, d fs.DirEntry, err error) error {
			if err != nil {
				return err
			}
			if d.IsDir() {
				if buildDirs[d.Name()] && path != root {
					return filepath.SkipDir
				}
				return nil
			}
			if src.name != "" && d.Name() != src.name || src.name == "" && filepath.Ext(path) != src.ext {
				return nil
			}
			rel, err := filepath.Rel(repoRoot, path)
			if err != nil {
				return err
			}
			rel = filepath.ToSlash(rel)
			if _, ok := exempt[rel]; ok {
				return nil
			}
			checked++
			if problem, err := checkHeader(path, src.header, src.blank); err != nil {
				return err
			} else if problem != "" {
				t.Errorf("%s: %s", rel, problem)
			}
			return nil
		})
		if err != nil {
			t.Fatal(err)
		}
		if checked == 0 {
			t.Errorf("no %s files found under %s", src.ext+src.name, src.dir)
		}
	}
}

func TestExemptFilesExist(t *testing.T) {
	for rel := range exempt {
		if _, err := os.Stat(filepath.Join(repoRoot, rel)); err != nil {
			t.Errorf("exempt file %s: %v; remove it from the list", rel, err)
		}
	}
}

func TestModuleCarriesLicenseAndNotice(t *testing.T) {
	for _, name := range []string{"LICENSE", "NOTICE"} {
		repo, err := os.ReadFile(filepath.Join(repoRoot, name))
		if err != nil {
			t.Fatal(err)
		}
		module, err := os.ReadFile(filepath.Join(repoRoot, "go", name))
		if err != nil {
			t.Fatal(err)
		}
		if !bytes.Equal(repo, module) {
			t.Errorf("go/%s differs from the repository's %s; copy it: cp %s go/%s", name, name, name, name)
		}
	}
}

// checkHeader returns what is wrong with a source file's license header,
// or "" when it starts with want, followed by a blank line when blank is
// set. The blank line keeps the header out of the package's doc comment.
func checkHeader(path, want string, blank bool) (string, error) {
	f, err := os.Open(path)
	if err != nil {
		return "", err
	}
	defer f.Close()
	s := bufio.NewScanner(f)
	var lines []string
	for len(lines) < 2 && s.Scan() {
		lines = append(lines, strings.TrimRight(s.Text(), "\r"))
	}
	if err := s.Err(); err != nil {
		return "", err
	}
	switch {
	case len(lines) == 0 || lines[0] != want:
		first := ""
		if len(lines) > 0 {
			first = lines[0]
		}
		if blank {
			return fmt.Sprintf("first line is %q, want %q followed by a blank line", first, want), nil
		}
		return fmt.Sprintf("first line is %q, want %q", first, want), nil
	case blank && (len(lines) < 2 || lines[1] != ""):
		return fmt.Sprintf("%q is not followed by a blank line, so it would join the doc comment below it", want), nil
	}
	return "", nil
}

// The check itself: a file without the header, or with the header run into
// a doc comment, is reported.
func TestCheckHeaderReportsBadFiles(t *testing.T) {
	cases := []struct {
		name, content string
		ok            bool
	}{
		{"good", header + "\n\n// Package p does things.\npackage p\n", true},
		{"good-crlf", header + "\r\n\r\npackage p\r\n", true},
		{"missing", "package p\n", false},
		{"empty", "", false},
		{"later", "// Package p does things.\n" + header + "\n\npackage p\n", false},
		{"other-license", "// SPDX-License-Identifier: MIT\n\npackage p\n", false},
		{"joins-doc-comment", header + "\n// Package p does things.\npackage p\n", false},
		{"header-only", header + "\n", false},
	}
	dir := t.TempDir()
	for _, c := range cases {
		path := filepath.Join(dir, c.name+".go")
		if err := os.WriteFile(path, []byte(c.content), 0o644); err != nil {
			t.Fatal(err)
		}
		problem, err := checkHeader(path, header, true)
		if err != nil {
			t.Fatal(err)
		}
		if got := problem == ""; got != c.ok {
			t.Errorf("%s: checkHeader = %q, want ok=%v", c.name, problem, c.ok)
		}
	}
}

// The same for Cargo manifests, whose header needs no blank line after it.
func TestCheckHeaderReportsBadManifests(t *testing.T) {
	cases := []struct {
		name, content string
		ok            bool
	}{
		{"good", tomlHeader + "\n\n[package]\nname = \"x\"\n", true},
		{"no-blank-line", tomlHeader + "\n[package]\n", true},
		{"missing", "[package]\nname = \"x\"\n", false},
		{"go-style", header + "\n\n[package]\n", false},
		{"later", "[package]\n" + tomlHeader + "\n", false},
		{"empty", "", false},
	}
	dir := t.TempDir()
	for _, c := range cases {
		path := filepath.Join(dir, c.name+".toml")
		if err := os.WriteFile(path, []byte(c.content), 0o644); err != nil {
			t.Fatal(err)
		}
		problem, err := checkHeader(path, tomlHeader, false)
		if err != nil {
			t.Fatal(err)
		}
		if got := problem == ""; got != c.ok {
			t.Errorf("%s: checkHeader = %q, want ok=%v", c.name, problem, c.ok)
		}
	}
}

// Every Rust crate under rust/ that is published (not publish = false)
// carries copies of LICENSE and NOTICE, and every copy a crate carries is
// identical to the repository's.
func TestCratesCarryLicenseAndNotice(t *testing.T) {
	var license, notice []byte
	for name, dst := range map[string]*[]byte{"LICENSE": &license, "NOTICE": &notice} {
		data, err := os.ReadFile(filepath.Join(repoRoot, name))
		if err != nil {
			t.Fatal(err)
		}
		*dst = data
	}
	crates := 0
	err := filepath.WalkDir(filepath.Join(repoRoot, "rust"), func(path string, d fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if d.IsDir() && buildDirs[d.Name()] {
			return filepath.SkipDir
		}
		if d.IsDir() || d.Name() != "Cargo.toml" {
			return nil
		}
		dir := filepath.Dir(path)
		rel, err := filepath.Rel(repoRoot, dir)
		if err != nil {
			return err
		}
		problems, isCrate, err := checkCrate(dir, license, notice)
		if err != nil {
			return err
		}
		if isCrate {
			crates++
		}
		for _, p := range problems {
			t.Errorf("%s: %s", filepath.ToSlash(rel), p)
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	if crates == 0 {
		t.Error("no crates found under rust/")
	}
}

// checkCrate checks the license files of the directory of a Cargo.toml. A
// manifest without a [package] section (a workspace's) is not a crate. A
// crate that can be published must carry LICENSE and NOTICE; any copy a
// crate carries must equal license or notice.
func checkCrate(dir string, license, notice []byte) (problems []string, isCrate bool, err error) {
	manifest, err := os.ReadFile(filepath.Join(dir, "Cargo.toml"))
	if err != nil {
		return nil, false, err
	}
	section, published := "", true
	for _, line := range strings.Split(string(manifest), "\n") {
		line = strings.TrimSpace(line)
		if strings.HasPrefix(line, "[") {
			section = line
			if section == "[package]" {
				isCrate = true
			}
			continue
		}
		if section == "[package]" && strings.Join(strings.Fields(line), " ") == "publish = false" {
			published = false
		}
	}
	if !isCrate {
		return nil, false, nil
	}
	for name, want := range map[string][]byte{"LICENSE": license, "NOTICE": notice} {
		data, err := os.ReadFile(filepath.Join(dir, name))
		switch {
		case errors.Is(err, os.ErrNotExist):
			if published {
				problems = append(problems, fmt.Sprintf("a published crate must carry %s; copy the repository's", name))
			}
		case err != nil:
			return nil, true, err
		case !bytes.Equal(data, want):
			problems = append(problems, fmt.Sprintf("%s differs from the repository's; copy it", name))
		}
	}
	sort.Strings(problems)
	return problems, true, nil
}

// The crate check itself, on synthetic crates.
func TestCheckCrateReportsBadCrates(t *testing.T) {
	license, notice := []byte("license\n"), []byte("notice\n")
	cases := []struct {
		name     string
		manifest string
		files    map[string]string
		crate    bool
		problems int
	}{
		{"published-with-copies", "[package]\nname = \"a\"\n", map[string]string{"LICENSE": "license\n", "NOTICE": "notice\n"}, true, 0},
		{"published-without-copies", "[package]\nname = \"a\"\n", nil, true, 2},
		{"published-stale-notice", "[package]\nname = \"a\"\n", map[string]string{"LICENSE": "license\n", "NOTICE": "old\n"}, true, 1},
		{"unpublished-without-copies", "[package]\nname = \"a\"\npublish = false\n", nil, true, 0},
		{"unpublished-stale-copy", "[package]\npublish   =   false\n", map[string]string{"LICENSE": "old\n"}, true, 1},
		{"publish-false-elsewhere", "[package]\nname = \"a\"\n[package.metadata.x]\npublish = false\n", nil, true, 2},
		{"workspace", "[workspace]\nmembers = []\n", nil, false, 0},
	}
	for _, c := range cases {
		dir := filepath.Join(t.TempDir(), c.name)
		if err := os.MkdirAll(dir, 0o755); err != nil {
			t.Fatal(err)
		}
		files := map[string]string{"Cargo.toml": c.manifest}
		for name, content := range c.files {
			files[name] = content
		}
		for name, content := range files {
			if err := os.WriteFile(filepath.Join(dir, name), []byte(content), 0o644); err != nil {
				t.Fatal(err)
			}
		}
		problems, crate, err := checkCrate(dir, license, notice)
		if err != nil {
			t.Fatal(err)
		}
		if crate != c.crate || len(problems) != c.problems {
			t.Errorf("%s: checkCrate = %q, crate=%v; want %d problems, crate=%v", c.name, problems, crate, c.problems, c.crate)
		}
	}
}
