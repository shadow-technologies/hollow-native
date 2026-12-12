// SPDX-License-Identifier: Apache-2.0

//go:build unix

package parity

import (
	"os"
	"os/exec"
	"os/signal"
	"sync"
	"syscall"
)

// killProcessGroup starts cmd in a process group of its own and makes its
// cancellation kill that whole group, so that a driver started through a
// wrapper (a shell script, cargo run) does not leave the real driver
// running when the wrapper is killed.
func killProcessGroup(cmd *exec.Cmd) {
	if cmd.SysProcAttr == nil {
		cmd.SysProcAttr = &syscall.SysProcAttr{}
	}
	cmd.SysProcAttr.Setpgid = true
	cmd.Cancel = func() error {
		// The group's id is the leader's pid; a negative pid signals the
		// whole group.
		if err := syscall.Kill(-cmd.Process.Pid, syscall.SIGKILL); err != nil {
			return cmd.Process.Kill()
		}
		return nil
	}
}

// running holds the process groups of the external drivers that are
// running now. A driver in a group of its own does not receive the
// signals the terminal sends to this process's group (Ctrl-C), so this
// process kills the groups itself when it is interrupted or terminated.
var running struct {
	sync.Mutex
	groups map[int]struct{}
	watch  sync.Once
}

// trackProcessGroup records the process group led by pid as running, and
// returns the function that forgets it once the process has ended.
func trackProcessGroup(pid int) (untrack func()) {
	running.watch.Do(killGroupsOnInterrupt)
	running.Lock()
	if running.groups == nil {
		running.groups = map[int]struct{}{}
	}
	running.groups[pid] = struct{}{}
	running.Unlock()
	return func() {
		running.Lock()
		delete(running.groups, pid)
		running.Unlock()
	}
}

// killGroupsOnInterrupt makes an interrupt or a termination of this
// process kill the running drivers' groups first, then end the process the
// way the signal would have without this handler.
func killGroupsOnInterrupt() {
	signals := make(chan os.Signal, 1)
	signal.Notify(signals, os.Interrupt, syscall.SIGTERM)
	go func() {
		sig := <-signals
		running.Lock()
		for pid := range running.groups {
			_ = syscall.Kill(-pid, syscall.SIGKILL)
		}
		running.Unlock()
		signal.Reset(sig)
		if s, ok := sig.(syscall.Signal); ok {
			_ = syscall.Kill(os.Getpid(), s)
		}
	}()
}
