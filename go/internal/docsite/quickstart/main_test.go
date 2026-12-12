// SPDX-License-Identifier: Apache-2.0

package main

import (
	"context"
	"os"
	"strings"
	"sync"
	"testing"
	"time"
)

// TestRun runs the first-run program and compares what it prints with the
// output the page quotes (TestDocsOutputBlocksAreTested in package docsite
// checks the page against the same file).
func TestRun(t *testing.T) {
	var out cycleOrderedOutput
	if err := run(context.Background(), t.TempDir(), 3, 10*time.Millisecond, &out); err != nil {
		t.Fatal(err)
	}
	const golden = "../testdata/output/quick-start.txt"
	if os.Getenv("DOCSITE_UPDATE") != "" {
		if err := os.WriteFile(golden, []byte(out.String()), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	want, err := os.ReadFile(golden)
	if err != nil {
		t.Fatal(err)
	}
	if got := out.String(); got != string(want) {
		t.Errorf("output changed; got:\n%s\nwant:\n%s", got, want)
	}
}

// cycleOrderedOutput collects the program's lines, written from two
// goroutines: the producer's from run, the consumer's from its refresh
// listener. The consumer can follow an announcement before RunCycle has
// returned and the producer printed the line of that cycle, so the two
// lines of a cycle can come in either order. The consumer prints one line
// per cycle; each is held until the producer has printed the line of its
// cycle, which gives the order the page shows (and the program shows when
// its goroutines take turns as usual).
type cycleOrderedOutput struct {
	mu       sync.Mutex
	out      strings.Builder
	held     []string
	produced int // producer lines written
	followed int // consumer lines written
}

func (o *cycleOrderedOutput) Write(p []byte) (int, error) {
	o.mu.Lock()
	defer o.mu.Unlock()
	// Each print is one whole line, written at once.
	for _, line := range strings.SplitAfter(string(p), "\n") {
		switch {
		case line == "":
		case strings.HasPrefix(line, "consumer:"):
			o.held = append(o.held, line)
		default:
			o.out.WriteString(line)
			if strings.HasPrefix(line, "producer:") {
				o.produced++
			}
		}
		for len(o.held) > 0 && o.followed < o.produced {
			o.out.WriteString(o.held[0])
			o.held, o.followed = o.held[1:], o.followed+1
		}
	}
	return len(p), nil
}

// String returns the lines in cycle order, then any consumer line no
// producer line came before.
func (o *cycleOrderedOutput) String() string {
	o.mu.Lock()
	defer o.mu.Unlock()
	return o.out.String() + strings.Join(o.held, "")
}

// A consumer line printed before the producer line of its cycle comes
// after it.
func TestCycleOrderedOutput(t *testing.T) {
	var o cycleOrderedOutput
	for _, line := range []string{
		"producer: cycle 1\n", "consumer: 1\n",
		"consumer: 2\n", "producer: cycle 2\n",
		"consumer: 3\n", "producer: cycle 3\n",
	} {
		_, _ = o.Write([]byte(line))
	}
	want := "producer: cycle 1\nconsumer: 1\nproducer: cycle 2\nconsumer: 2\nproducer: cycle 3\nconsumer: 3\n"
	if got := o.String(); got != want {
		t.Errorf("got\n%s\nwant\n%s", got, want)
	}
}
