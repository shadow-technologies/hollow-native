// SPDX-License-Identifier: Apache-2.0

package diff

import (
	"github.com/shadow-technologies/hollow-native/go/history"
	"github.com/shadow-technologies/hollow-native/go/read"
)

// Result is the difference between two states, by object type.
type Result struct {
	// TypeChanges lists the object types that differ: the before state's
	// types in its order, then the types only the after state has.
	TypeChanges []history.TypeChange
}

// Objects compares every object type of two states, as Java's HollowDiff
// does: records are matched by primary key, so the states may belong to
// different delta chains (see history.TypeChange, which also describes how
// a type without a primary key is compared). Collection types are not
// listed; a changed collection shows as a modified field of the records
// that reference it. Types that did not change are left out, and so is a
// type that cannot be compared.
func Objects(before, after read.Engine) Result {
	var result Result
	add := func(name string) {
		change, err := history.DiffObjects(before, after, name)
		if err == nil && change.Changed() {
			result.TypeChanges = append(result.TypeChanges, change)
		}
	}
	for _, t := range before.Types {
		if t.Object != nil {
			add(t.Schema.Name)
		}
	}
	for _, t := range after.Types {
		if _, ok := before.Type(t.Schema.Name); !ok && t.Object != nil {
			add(t.Schema.Name)
		}
	}
	return result
}
