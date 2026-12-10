// SPDX-License-Identifier: Apache-2.0

//go:build !unix

package parity

import "os/exec"

// killProcessGroup leaves cmd's default cancellation, which kills the
// process itself, in place: process groups are a Unix notion.
func killProcessGroup(*exec.Cmd) {}
