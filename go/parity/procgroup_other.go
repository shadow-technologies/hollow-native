// SPDX-License-Identifier: Apache-2.0

//go:build !unix

package parity

import "os/exec"

// Without process groups the driver stays in this process's console
// group and receives its interrupts.
func startDriver(cmd *exec.Cmd) (func(), error) {
	return func() {}, cmd.Start()
}
