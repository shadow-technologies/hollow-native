// SPDX-License-Identifier: Apache-2.0

package licensecheck_test

import (
	"bufio"
	"bytes"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

const (
	header   = "// SPDX-License-Identifier: Apache-2.0"
	repoRoot = "../../.."
)

// exempt lists files, relative to the repository root, that need no header.
var exempt = map[string]string{
	"go/internal/docsite/movieapi/api_gen.go": "the documentation's sample of hollow-codegen's default output",
}

// sources are the directories, relative to the repository root, whose source
// files must carry the header, with the extension of those files.
var sources = []struct{ dir, ext string }{
	{"go", ".go"},
	{"parity/java", ".java"},
	{"tools/java-fixtures", ".java"},
}

func TestSourcesHaveSPDXHeader(t *testing.T) {
	for _, src := range sources {
		checked := 0
		root := filepath.Join(repoRoot, src.dir)
		err := filepath.WalkDir(root, func(path string, d fs.DirEntry, err error) error {
			if err != nil {
				return err
			}
			if d.IsDir() {
				// Build outputs are not sources.
				if d.Name() == "build" && path != root {
					return filepath.SkipDir
				}
				return nil
			}
			if filepath.Ext(path) != src.ext {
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
			if problem, err := checkHeader(path); err != nil {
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
			t.Errorf("no %s files found under %s", src.ext, src.dir)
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
// or "" when it starts with the header followed by a blank line. The blank
// line keeps the header out of the package's doc comment.
func checkHeader(path string) (string, error) {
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
	case len(lines) == 0 || lines[0] != header:
		first := ""
		if len(lines) > 0 {
			first = lines[0]
		}
		return fmt.Sprintf("first line is %q, want %q followed by a blank line", first, header), nil
	case len(lines) < 2 || lines[1] != "":
		return fmt.Sprintf("%q is not followed by a blank line, so it would join the doc comment below it", header), nil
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
		problem, err := checkHeader(path)
		if err != nil {
			t.Fatal(err)
		}
		if got := problem == ""; got != c.ok {
			t.Errorf("%s: checkHeader = %q, want ok=%v", c.name, problem, c.ok)
		}
	}
}
