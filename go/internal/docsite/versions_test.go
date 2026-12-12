// SPDX-License-Identifier: Apache-2.0

package docsite

// The version compatibility matrix (which release of each implementation
// was verified against which release of Java Hollow) is recorded in
// docs/compatibility/versions.json. The tables on
// docs/compatibility/versions.md and in the repository's README.md are
// generated from that file, between the markers
// <!-- versions:<table>:begin --> and <!-- versions:<table>:end -->;
// TestDocsVersionMatrix fails when they differ from what the file
// produces, and -update rewrites them. The file itself is checked against
// each implementation's changelog, so that a release cannot be made
// without its row.

import (
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"testing"
)

const (
	versionsFile = "compatibility/versions.json"
	versionsPage = "compatibility/versions.md"
	baselinePage = "compatibility/reference-baseline.md"
	repoRoot     = "../../.."
	releasesURL  = "https://github.com/shadow-technologies/hollow-native/releases/tag/"
)

// versionData is docs/compatibility/versions.json.
type versionData struct {
	Implementations []versionImpl    `json:"implementations"`
	Releases        []versionRelease `json:"releases"`
}

// versionImpl is one implementation: its name in the file, its name in the
// tables, its changelog (relative to the repository root) and the prefix
// of its release tags.
type versionImpl struct {
	Name      string `json:"name"`
	Label     string `json:"label"`
	Changelog string `json:"changelog"`
	TagPrefix string `json:"tagPrefix"`
}

// versionRelease is one release of an implementation and the Java Hollow
// release it was verified against.
type versionRelease struct {
	Implementation string `json:"implementation"`
	Version        string `json:"version"`
	Date           string `json:"date"`
	Java           string `json:"java"`
}

var (
	plainVersion     = regexp.MustCompile(`^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$`)
	plainDate        = regexp.MustCompile(`^[0-9]{4}-[0-9]{2}-[0-9]{2}$`)
	changelogRelease = regexp.MustCompile(`(?m)^## \[([0-9]+\.[0-9]+\.[0-9]+)\] - ([0-9]{4}-[0-9]{2}-[0-9]{2})$`)
	changelogHeading = regexp.MustCompile(`(?m)^## `)
	baselineRelease  = regexp.MustCompile(`(?m)^\| Release \| Java Hollow ([0-9]+\.[0-9]+\.[0-9]+) \|$`)
)

// versionLess orders dotted versions numerically.
func versionLess(a, b string) bool {
	as, bs := strings.Split(a, "."), strings.Split(b, ".")
	for i := 0; i < len(as) && i < len(bs); i++ {
		x, _ := strconv.Atoi(as[i])
		y, _ := strconv.Atoi(bs[i])
		if x != y {
			return x < y
		}
	}
	return len(as) < len(bs)
}

// TestDocsVersionMatrix checks docs/compatibility/versions.json against the
// changelogs and the reference baseline, and that the generated tables are
// what the file produces. With -update it rewrites the tables.
func TestDocsVersionMatrix(t *testing.T) {
	var data versionData
	if err := json.Unmarshal([]byte(readFile(t, filepath.Join(docsDir, versionsFile))), &data); err != nil {
		t.Fatalf("docs/%s: %v", versionsFile, err)
	}
	baseline := baselineRelease.FindStringSubmatch(readFile(t, filepath.Join(docsDir, baselinePage)))
	if baseline == nil {
		t.Fatalf("docs/%s: no \"| Release | Java Hollow X.Y.Z |\" row", baselinePage)
	}

	impls := map[string]versionImpl{}
	for _, impl := range data.Implementations {
		if impl.Name == "" || impl.Label == "" || impl.Changelog == "" || impl.TagPrefix == "" {
			t.Errorf("docs/%s: implementation %+v has an empty field", versionsFile, impl)
		}
		if _, dup := impls[impl.Name]; dup {
			t.Errorf("docs/%s: implementation %s is listed twice", versionsFile, impl.Name)
		}
		impls[impl.Name] = impl
	}
	recorded := map[string]map[string]versionRelease{} // implementation, version
	for _, r := range data.Releases {
		where := fmt.Sprintf("docs/%s: release %s %s", versionsFile, r.Implementation, r.Version)
		if _, ok := impls[r.Implementation]; !ok {
			t.Errorf("%s: unknown implementation", where)
			continue
		}
		if !plainVersion.MatchString(r.Version) || !plainVersion.MatchString(r.Java) || !plainDate.MatchString(r.Date) {
			t.Errorf("%s: version, java and date must be X.Y.Z, X.Y.Z and YYYY-MM-DD", where)
			continue
		}
		if versionLess(baseline[1], r.Java) {
			t.Errorf("%s: verified against Java Hollow %s, newer than the reference baseline (%s)", where, r.Java, baseline[1])
		}
		if recorded[r.Implementation] == nil {
			recorded[r.Implementation] = map[string]versionRelease{}
		}
		if _, dup := recorded[r.Implementation][r.Version]; dup {
			t.Errorf("%s: listed twice", where)
		}
		recorded[r.Implementation][r.Version] = r
	}

	// Each changelog and the file list the same releases, and a release's
	// changelog section names the Java Hollow version the file gives.
	for _, impl := range data.Implementations {
		text, err := os.ReadFile(filepath.Join(repoRoot, impl.Changelog))
		if errors.Is(err, fs.ErrNotExist) {
			if len(recorded[impl.Name]) != 0 {
				t.Errorf("docs/%s: %s has releases, but %s does not exist", versionsFile, impl.Label, impl.Changelog)
			}
			continue
		}
		if err != nil {
			t.Fatal(err)
		}
		changelog := string(text)
		released := map[string]bool{}
		for _, m := range changelogRelease.FindAllStringSubmatchIndex(changelog, -1) {
			version, date := changelog[m[2]:m[3]], changelog[m[4]:m[5]]
			released[version] = true
			r, ok := recorded[impl.Name][version]
			if !ok {
				t.Errorf("%s releases %s, which docs/%s does not list: add it, then run\n\tgo test ./internal/docsite -run TestDocsVersionMatrix -update",
					impl.Changelog, version, versionsFile)
				continue
			}
			if r.Date != date {
				t.Errorf("docs/%s: %s %s is dated %s, and %s in %s", versionsFile, impl.Label, version, r.Date, date, impl.Changelog)
			}
			section := changelog[m[1]:]
			if next := changelogHeading.FindStringIndex(section); next != nil {
				section = section[:next[0]]
			}
			if !strings.Contains(section, "Java Hollow "+r.Java) {
				t.Errorf("%s: the section of %s does not name Java Hollow %s, the version docs/%s gives for it", impl.Changelog, version, r.Java, versionsFile)
			}
		}
		for version := range recorded[impl.Name] {
			if !released[version] {
				t.Errorf("docs/%s: %s %s has no dated section in %s", versionsFile, impl.Label, version, impl.Changelog)
			}
		}
	}

	tables := map[string]string{
		"matrix":   renderVersionMatrix(data),
		"releases": renderVersionReleases(data, impls),
	}
	for _, target := range []struct {
		path   string
		name   string
		tables []string
	}{
		{filepath.Join(docsDir, versionsPage), "docs/" + versionsPage, []string{"matrix", "releases"}},
		{filepath.Join(repoRoot, "README.md"), "README.md", []string{"matrix"}},
	} {
		page := readFile(t, target.path)
		updated := page
		for _, table := range target.tables {
			begin := "<!-- versions:" + table + ":begin -->\n"
			end := "<!-- versions:" + table + ":end -->"
			before, rest, ok1 := strings.Cut(updated, begin)
			have, after, ok2 := strings.Cut(rest, end)
			if !ok1 || !ok2 {
				t.Errorf("%s: no %s ... %s section", target.name, strings.TrimSpace(begin), end)
				continue
			}
			if have != tables[table] {
				if !*update {
					t.Errorf("%s: the %s table differs from docs/%s; regenerate it with\n\tgo test ./internal/docsite -run TestDocsVersionMatrix -update",
						target.name, table, versionsFile)
				}
				updated = before + begin + tables[table] + end + after
			}
		}
		if *update && updated != page {
			if err := os.WriteFile(target.path, []byte(updated), 0o644); err != nil {
				t.Fatal(err)
			}
		}
	}
}

const versionsGenerated = "<!-- Generated from docs/" + versionsFile + " by go test ./internal/docsite -run TestDocsVersionMatrix -update; edit that file, not this section. -->\n\n"

// renderVersionMatrix writes one row per Java Hollow release, newest first,
// and one column per implementation: the releases of that implementation
// verified against that Java release, as a range when there are several.
func renderVersionMatrix(data versionData) string {
	byJava := map[string]map[string][]string{} // java, implementation, versions
	hasRelease := map[string]bool{}
	var javas []string
	for _, r := range data.Releases {
		if byJava[r.Java] == nil {
			byJava[r.Java] = map[string][]string{}
			javas = append(javas, r.Java)
		}
		byJava[r.Java][r.Implementation] = append(byJava[r.Java][r.Implementation], r.Version)
		hasRelease[r.Implementation] = true
	}
	sort.Slice(javas, func(i, j int) bool { return versionLess(javas[j], javas[i]) })

	var b strings.Builder
	b.WriteString(versionsGenerated)
	b.WriteString("| Java Hollow |")
	for _, impl := range data.Implementations {
		b.WriteString(" " + impl.Label + " |")
	}
	b.WriteString("\n| --- |" + strings.Repeat(" --- |", len(data.Implementations)) + "\n")
	for _, java := range javas {
		b.WriteString("| " + java + " |")
		for _, impl := range data.Implementations {
			versions := byJava[java][impl.Name]
			sort.Slice(versions, func(i, j int) bool { return versionLess(versions[i], versions[j]) })
			switch {
			case !hasRelease[impl.Name]:
				b.WriteString(" not released yet |")
			case len(versions) == 0:
				b.WriteString(" none |")
			case len(versions) == 1:
				b.WriteString(" v" + versions[0] + " |")
			default:
				b.WriteString(" v" + versions[0] + " to v" + versions[len(versions)-1] + " |")
			}
		}
		b.WriteString("\n")
	}
	b.WriteString("\n") // a blank line ends the table before the end marker
	return b.String()
}

// renderVersionReleases lists every release, newest first, with its date
// and the Java Hollow release it was verified against.
func renderVersionReleases(data versionData, impls map[string]versionImpl) string {
	releases := append([]versionRelease(nil), data.Releases...)
	sort.SliceStable(releases, func(i, j int) bool {
		a, b := releases[i], releases[j]
		if a.Date != b.Date {
			return a.Date > b.Date
		}
		if a.Implementation != b.Implementation {
			return a.Implementation < b.Implementation
		}
		return versionLess(b.Version, a.Version)
	})
	var b strings.Builder
	b.WriteString(versionsGenerated)
	b.WriteString("| Release | Date | Verified against |\n| --- | --- | --- |\n")
	for _, r := range releases {
		impl := impls[r.Implementation]
		fmt.Fprintf(&b, "| [%s v%s](%s%s%s) | %s | Java Hollow %s |\n",
			impl.Label, r.Version, releasesURL, impl.TagPrefix, r.Version, r.Date, r.Java)
	}
	b.WriteString("\n") // a blank line ends the table before the end marker
	return b.String()
}
