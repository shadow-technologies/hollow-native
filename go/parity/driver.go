// SPDX-License-Identifier: Apache-2.0

// Package parity is the cross-language conformance suite for Hollow
// implementations. It drives the Java reference implementation and an
// implementation under test through the same driver protocol
// (parity/README.md), then compares what each side produced and what each
// side sees when consuming the other's blobs.
package parity

import (
	"bufio"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
)

// Driver runs parity protocol commands against one Hollow implementation.
type Driver interface {
	// Name identifies the implementation ("java", "go", ...).
	Name() string
	// Run executes one protocol command, e.g. Run("produce", "--scenario", ...).
	Run(args ...string) error
	Close() error
}

// FuncDriver is an in-process driver.
type FuncDriver struct {
	ImplName string
	Fn       func(args []string) error
}

func (d FuncDriver) Name() string             { return d.ImplName }
func (d FuncDriver) Run(args ...string) error { return d.Fn(args) }
func (d FuncDriver) Close() error             { return nil }

// ExecDriver runs an external driver binary once per command. It is how
// implementations in other languages plug into the suite.
type ExecDriver struct {
	ImplName string
	Command  []string
}

func (d ExecDriver) Name() string { return d.ImplName }
func (d ExecDriver) Close() error { return nil }

func (d ExecDriver) Run(args ...string) error {
	cmd := exec.Command(d.Command[0], append(append([]string(nil), d.Command[1:]...), args...)...)
	out, err := cmd.CombinedOutput()
	if err != nil {
		return fmt.Errorf("%s %s: %w\n%s", d.ImplName, args[0], err, head(string(out), 40))
	}
	return nil
}

// RepoRoot locates the repository root (the directory holding parity/java).
func RepoRoot() (string, error) {
	dir, err := os.Getwd()
	if err != nil {
		return "", err
	}
	for {
		if _, err := os.Stat(filepath.Join(dir, "parity", "java", "build.sh")); err == nil {
			return dir, nil
		}
		parent := filepath.Dir(dir)
		if parent == dir {
			return "", errors.New("repository root not found (no parity/java/build.sh in any parent directory)")
		}
		dir = parent
	}
}

// ErrNoJava reports that the Java reference driver cannot run here.
var ErrNoJava = errors.New("java reference driver unavailable")

// BuildJavaDriver builds the Java reference driver and returns its jar path.
// It returns an error wrapping ErrNoJava when the JDK or the Hollow submodule
// is missing.
func BuildJavaDriver(repoRoot string) (string, error) {
	for _, tool := range []string{"java", "javac", "jar"} {
		if _, err := exec.LookPath(tool); err != nil {
			return "", fmt.Errorf("%w: %s not on PATH", ErrNoJava, tool)
		}
	}
	if _, err := os.Stat(filepath.Join(repoRoot, "third_party", "hollow-java", "hollow", "src")); err != nil {
		return "", fmt.Errorf("%w: Hollow submodule not initialized (git submodule update --init --recursive)", ErrNoJava)
	}
	out, err := exec.Command(filepath.Join(repoRoot, "parity", "java", "build.sh")).Output()
	if err != nil {
		var exitErr *exec.ExitError
		if errors.As(err, &exitErr) {
			return "", fmt.Errorf("build java driver: %w\n%s", err, head(string(exitErr.Stderr), 40))
		}
		return "", fmt.Errorf("build java driver: %w", err)
	}
	return strings.TrimSpace(string(out)), nil
}

// JavaDriver is the reference driver. It keeps one JVM alive in the driver's
// serve mode, so commands do not pay JVM startup each time.
type JavaDriver struct {
	mu     sync.Mutex
	cmd    *exec.Cmd
	stdin  io.WriteCloser
	stdout *bufio.Reader
	stderr *tailBuffer
}

// StartJavaDriver builds (if needed) and starts the Java reference driver.
func StartJavaDriver(repoRoot string) (*JavaDriver, error) {
	jar, err := BuildJavaDriver(repoRoot)
	if err != nil {
		return nil, err
	}
	cmd := exec.Command("java", "-Xmx1g", "-jar", jar, "serve")
	stdin, err := cmd.StdinPipe()
	if err != nil {
		return nil, err
	}
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		return nil, err
	}
	d := &JavaDriver{cmd: cmd, stdin: stdin, stdout: bufio.NewReaderSize(stdout, 1<<16), stderr: &tailBuffer{limit: 1 << 16}}
	cmd.Stderr = d.stderr
	if err := cmd.Start(); err != nil {
		return nil, err
	}
	return d, nil
}

func (d *JavaDriver) Name() string { return "java" }

func (d *JavaDriver) Run(args ...string) error {
	d.mu.Lock()
	defer d.mu.Unlock()
	line, err := json.Marshal(args)
	if err != nil {
		return err
	}
	if _, err := d.stdin.Write(append(line, '\n')); err != nil {
		return fmt.Errorf("java driver: %w\n%s", err, d.stderr.String())
	}
	reply, err := d.stdout.ReadBytes('\n')
	if err != nil {
		return fmt.Errorf("java driver died: %w\n%s", err, d.stderr.String())
	}
	var status struct {
		OK    bool   `json:"ok"`
		Error string `json:"error"`
	}
	if err := json.Unmarshal(reply, &status); err != nil {
		return fmt.Errorf("java driver: malformed reply %q", reply)
	}
	if !status.OK {
		return fmt.Errorf("java %s: %s", args[0], head(status.Error, 12))
	}
	return nil
}

func (d *JavaDriver) Close() error {
	d.mu.Lock()
	defer d.mu.Unlock()
	d.stdin.Close()
	return d.cmd.Wait()
}

// tailBuffer keeps the last limit bytes written to it.
type tailBuffer struct {
	mu    sync.Mutex
	limit int
	data  []byte
}

func (b *tailBuffer) Write(p []byte) (int, error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	b.data = append(b.data, p...)
	if len(b.data) > b.limit {
		b.data = b.data[len(b.data)-b.limit:]
	}
	return len(p), nil
}

func (b *tailBuffer) String() string {
	b.mu.Lock()
	defer b.mu.Unlock()
	return string(b.data)
}

// head returns at most the first n lines of s, which is where stack traces
// and error summaries carry their cause.
func head(s string, n int) string {
	lines := strings.Split(strings.TrimRight(s, "\n"), "\n")
	if len(lines) > n {
		lines = append(lines[:n], fmt.Sprintf("... (%d more lines)", len(lines)-n))
	}
	return strings.Join(lines, "\n")
}
