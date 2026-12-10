// SPDX-License-Identifier: Apache-2.0

//go:build unix

package parity

import (
	"errors"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"
)

// hangingBody is a fake driver's body that starts a child sleeping far
// longer than any test timeout, records the child's pid, and waits for it.
const hangingBody = "sleep 600 &\necho $! > child.pid\nwait"

// fakeDriver writes a shell script that stands for an external driver. It
// runs in a directory of its own, records its pid there, then runs body.
// It returns the script and a function that reads the pids recorded by a
// script running hangingBody: its own and its child's.
func fakeDriver(t *testing.T, body string) (string, func() []int) {
	t.Helper()
	dir := t.TempDir()
	script := filepath.Join(dir, "driver.sh")
	content := "#!/bin/sh\n" +
		"cd '" + dir + "' || exit 1\n" +
		"echo $$ > shell.pid\n" +
		body + "\n"
	if err := os.WriteFile(script, []byte(content), 0o755); err != nil {
		t.Fatal(err)
	}
	pids := func() []int {
		var out []int
		for _, name := range []string{"shell.pid", "child.pid"} {
			data, err := os.ReadFile(filepath.Join(dir, name))
			if err != nil {
				t.Fatalf("the fake driver did not record %s: %v", name, err)
			}
			pid, err := strconv.Atoi(strings.TrimSpace(string(data)))
			if err != nil {
				t.Fatal(err)
			}
			out = append(out, pid)
		}
		return out
	}
	return script, pids
}

// gone reports whether a process has exited (a zombie counts as exited:
// it no longer runs, only its exit status waits to be collected).
func gone(pid int) bool {
	if data, err := os.ReadFile("/proc/" + strconv.Itoa(pid) + "/stat"); err == nil {
		// pid (comm) state ...: the state follows the last ')'.
		s := string(data)
		if i := strings.LastIndexByte(s, ')'); i >= 0 && i+2 < len(s) {
			return s[i+2] == 'Z'
		}
	}
	return errors.Is(syscall.Kill(pid, 0), syscall.ESRCH)
}

func requireGone(t *testing.T, pids []int) {
	t.Helper()
	deadline := time.Now().Add(5 * time.Second)
	for _, pid := range pids {
		for !gone(pid) {
			if time.Now().After(deadline) {
				_ = syscall.Kill(pid, syscall.SIGKILL)
				t.Fatalf("process %d is still running after the timeout", pid)
			}
			time.Sleep(20 * time.Millisecond)
		}
	}
}

// A hung external driver is killed when the suite's command timeout
// expires, with the processes it started, and the suite reports the hang.
func TestSuiteKillsHungExternalDriver(t *testing.T) {
	script, pids := fakeDriver(t, hangingBody)
	s := &Suite{CommandTimeout: 300 * time.Millisecond}
	d := ExecDriver{ImplName: "fake", Command: []string{script}}
	start := time.Now()
	err := s.run(d, "dump", "--blobs", "x")
	elapsed := time.Since(start)
	if err == nil || !strings.Contains(err.Error(), "hang") || !strings.Contains(err.Error(), "killed") {
		t.Fatalf("run = %v, want a hang reported as killed", err)
	}
	if !strings.HasPrefix(err.Error(), "fake dump:") {
		t.Errorf("error %q does not name the driver and the command", err)
	}
	// Killing the whole process group closes the output pipe at once; the
	// suite does not have to wait for killWaitDelay.
	if elapsed > killWaitDelay {
		t.Errorf("run returned after %s; the driver's processes were not all killed at the timeout", elapsed)
	}
	requireGone(t, pids())
}

// ExecDriver.Timeout bounds Run the same way, outside a Suite.
func TestExecDriverTimeoutKills(t *testing.T) {
	script, pids := fakeDriver(t, hangingBody)
	d := ExecDriver{ImplName: "fake", Command: []string{script}, Timeout: 300 * time.Millisecond}
	if err := d.Run("bench"); err == nil || !strings.Contains(err.Error(), "hang") {
		t.Fatalf("Run = %v, want a hang", err)
	}
	requireGone(t, pids())
}

// Commands that finish in time behave as before: success is nil, a failure
// carries the exit status and the driver's output.
func TestExecDriverWithinTimeout(t *testing.T) {
	ok, _ := fakeDriver(t, "exit 0")
	failing, _ := fakeDriver(t, "echo 'dump is not implemented yet' >&2\nexit 3")
	s := &Suite{CommandTimeout: 30 * time.Second}
	if err := s.run(ExecDriver{ImplName: "fake", Command: []string{ok}}, "dump"); err != nil {
		t.Errorf("run of a command that succeeds = %v", err)
	}
	err := s.run(ExecDriver{ImplName: "fake", Command: []string{failing}}, "dump")
	if err == nil || !strings.Contains(err.Error(), "exit status 3") || !strings.Contains(err.Error(), "not implemented yet") || strings.Contains(err.Error(), "hang") {
		t.Errorf("run of a failing command = %v, want its exit status and output, not a hang", err)
	}
}

// A driver that cannot stop its commands still has the hang reported.
func TestSuiteReportsHangOfOtherDrivers(t *testing.T) {
	release := make(chan struct{})
	defer close(release)
	d := FuncDriver{ImplName: "blocked", Fn: func([]string) error { <-release; return nil }}
	s := &Suite{CommandTimeout: 100 * time.Millisecond}
	if err := s.run(d, "produce"); err == nil || !strings.Contains(err.Error(), "hang") {
		t.Fatalf("run = %v, want a hang", err)
	}
}
