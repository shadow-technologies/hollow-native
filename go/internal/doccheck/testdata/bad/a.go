// SPDX-License-Identifier: Apache-2.0

// Package bad has one of each documentation problem; see [Missing].
package bad

func Undocumented() {}

// This comment does not start with the function's name.
func Misnamed() {}

// Thing is documented, but its field is not.
type Thing struct {
	Field int
}

// Iface is documented, but its method is not.
type Iface interface {
	Do()
}

var (
	Loose = 1
)

// Linked links to [github.com/shadow-technologies/hollow-native/go/schema.NoSuchType],
// to [github.com/shadow-technologies/hollow-native/go/internal/keypath], and
// to [strings.NoSuchFunc] in the standard library, which is not checked,
// and mentions read.NoSuchEngine and read.Engine.ApplyDelta in plain text.
func Linked() {}
