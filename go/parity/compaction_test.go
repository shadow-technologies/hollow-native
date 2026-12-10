// SPDX-License-Identifier: Apache-2.0

package parity_test

import (
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/parity"
	"github.com/shadow-technologies/hollow-native/go/parity/godriver"
	"github.com/shadow-technologies/hollow-native/go/producer"
	"github.com/shadow-technologies/hollow-native/go/write"
)

type compactionPerson struct {
	ID   int64 `hollow:"id,key"`
	Name string
}

type compactionMovie struct {
	ID    int64 `hollow:"id,key"`
	Title string
	Tags  []string `hollow:"tags,set"`
	Cast  []compactionPerson
	Votes map[string]int64
}

// TestCompactionThroughJava produces a delta chain with Go's producer that
// includes compaction cycles, unbounded and gradual, and has Java Hollow
// consume it: at every version, the state Java reaches through the deltas
// (and back through the reverse deltas) must be the state of that
// version's snapshot, ordinals included, and Java and Go must see the same
// data.
func TestCompactionThroughJava(t *testing.T) {
	root, err := parity.RepoRoot()
	if err != nil {
		t.Fatal(err)
	}
	java, err := parity.StartJavaDriver(root)
	if err != nil {
		if errors.Is(err, parity.ErrNoJava) && os.Getenv("HOLLOW_PARITY_REQUIRE_JAVA") == "" {
			t.Skipf("skipping: %v", err)
		}
		t.Fatal(err)
	}
	defer java.Close()

	dir := t.TempDir()
	pub, err := producer.NewFilesystemPublisher(dir)
	if err != nil {
		t.Fatal(err)
	}
	next := int64(0)
	p, err := producer.New(pub, producer.WithVersionMinter(producer.VersionMinterFunc(func() int64 { next++; return next })),
		producer.WithBlobStagingDir(t.TempDir()))
	if err != nil {
		t.Fatal(err)
	}
	if err := p.InitializeDataModelFromStructs(compactionMovie{}); err != nil {
		t.Fatal(err)
	}
	moviesWhere := func(keep func(id int) bool) func(*producer.WriteState) error {
		return func(s *producer.WriteState) error {
			for id := range 400 {
				if !keep(id) {
					continue
				}
				m := compactionMovie{
					ID:    int64(id),
					Title: fmt.Sprintf("movie %d", id),
					Tags:  []string{fmt.Sprintf("tag-%d", id%7), fmt.Sprintf("only-%d", id)},
					Cast:  []compactionPerson{{ID: int64(id % 50), Name: fmt.Sprintf("person %d", id%50)}, {ID: int64(1000 + id), Name: "extra"}},
					Votes: map[string]int64{"up": int64(id), "down": int64(id % 3)},
				}
				if _, err := s.Add(m); err != nil {
					return err
				}
			}
			return nil
		}
	}
	ctx := context.Background()
	var versions []int64
	cycle := func(populate func(*producer.WriteState) error) {
		t.Helper()
		v, err := p.RunCycle(ctx, populate)
		if err != nil {
			t.Fatal(err)
		}
		versions = append(versions, v)
	}
	compact := func(config write.CompactionConfig) int {
		t.Helper()
		n := 0
		for range 100 {
			v, err := p.RunCompactionCycle(ctx, config)
			if err != nil {
				t.Fatal(err)
			}
			if v == producer.VersionNone {
				return n
			}
			versions = append(versions, v)
			n++
		}
		t.Fatalf("compaction did not converge")
		return n
	}
	cycle(moviesWhere(func(int) bool { return true }))
	cycle(moviesWhere(func(id int) bool { return id%3 == 0 }))
	if n := compact(write.CompactionConfig{}); n == 0 {
		t.Fatalf("nothing was compacted")
	} else {
		t.Logf("unbounded compaction: %d cycles", n)
	}
	cycle(moviesWhere(func(id int) bool { return id%3 == 0 && id%2 == 0 }))
	if n := compact(write.CompactionConfig{ApproxDeltaBytesPerCycle: 2000}); n < 2 {
		t.Fatalf("gradual compaction took %d cycles", n)
	} else {
		t.Logf("gradual compaction: %d cycles", n)
	}
	cycle(moviesWhere(func(id int) bool { return id%6 == 0 || id > 390 }))

	t.Logf("chain of %d versions: %v", len(versions), versions)

	var forward, backward []string
	forward = append(forward, fmt.Sprintf("snapshot:%d", versions[0]))
	backward = append(backward, fmt.Sprintf("snapshot:%d", versions[len(versions)-1]))
	for i := 1; i < len(versions); i++ {
		forward = append(forward, fmt.Sprintf("delta:%d-%d", versions[i-1], versions[i]))
		j := len(versions) - 1 - i
		backward = append(backward, fmt.Sprintf("reversedelta:%d-%d", versions[j+1], versions[j]))
	}
	javaForward := dumpSteps(t, java, dir, "java-forward", forward)
	javaBackward := dumpSteps(t, java, dir, "java-backward", backward)
	goForward := dumpSteps(t, parity.FuncDriver{ImplName: "go", Fn: godriver.Run}, dir, "go-forward", forward)
	for i, v := range versions {
		snap := dumpSteps(t, java, dir, fmt.Sprintf("java-snapshot-%d", v), []string{fmt.Sprintf("snapshot:%d", v)})[0]
		back := javaBackward[len(versions)-1-i]
		for _, c := range []struct {
			what string
			got  stepDump
		}{{"forward deltas", javaForward[i]}, {"reverse deltas", back}} {
			if c.got.ordinal != snap.ordinal || c.got.checksum != snap.checksum {
				t.Fatalf("version %d: Java's state through the %s differs from the snapshot\n%s", v, c.what, firstDiff(c.got.ordinal, snap.ordinal))
			}
		}
		if goForward[i].logical != javaForward[i].logical {
			t.Fatalf("version %d: Go and Java see different data\n%s", v, firstDiff(goForward[i].logical, javaForward[i].logical))
		}
	}
}

type stepDump struct {
	ordinal, checksum, logical string
}

// dumpSteps runs a driver's dump command over steps and returns each
// step's dumps, without blob header tags (deltas and snapshots of a
// version carry the same tags, but a chain's first snapshot does not).
func dumpSteps(t *testing.T, d parity.Driver, blobs, name string, steps []string) []stepDump {
	t.Helper()
	out := filepath.Join(filepath.Dir(blobs), name)
	args := append([]string{"dump", "--blobs", blobs, "--out", out, "--mode", "both"}, steps...)
	if err := d.Run(args...); err != nil {
		t.Fatalf("%s dump: %v", d.Name(), err)
	}
	var dumps []stepDump
	for i := range steps {
		read := func(kind string) string {
			data, err := os.ReadFile(filepath.Join(out, fmt.Sprintf("step-%d.%s.dump", i, kind)))
			if err != nil {
				msg, _ := os.ReadFile(filepath.Join(out, fmt.Sprintf("step-%d.error", i)))
				t.Fatalf("%s dump step %d (%s): %v %s", d.Name(), i, steps[i], err, msg)
			}
			var lines []string
			for _, line := range strings.Split(string(data), "\n") {
				if !strings.HasPrefix(line, "tag ") {
					lines = append(lines, line)
				}
			}
			return strings.Join(lines, "\n")
		}
		dumps = append(dumps, stepDump{ordinal: read("ordinal"), checksum: read("checksum"), logical: read("logical")})
	}
	return dumps
}

func firstDiff(a, b string) string {
	la, lb := strings.Split(a, "\n"), strings.Split(b, "\n")
	for i := range max(len(la), len(lb)) {
		var x, y string
		if i < len(la) {
			x = la[i]
		}
		if i < len(lb) {
			y = lb[i]
		}
		if x != y {
			return fmt.Sprintf("line %d:\n  %s\n  %s", i+1, x, y)
		}
	}
	return "(no difference)"
}
