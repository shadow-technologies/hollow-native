// SPDX-License-Identifier: Apache-2.0

package validation

import (
	"fmt"
	"math/bits"
	"slices"
	"strconv"
	"strings"

	"github.com/shadow-technologies/hollow-native/go/index"
	"github.com/shadow-technologies/hollow-native/go/read"
)

// keysOf indexes, by the given field paths, the records of an object type
// at the given ordinals of a state, and none of its other records: an index
// of a view of the type that holds only those records. It reads the keys of
// a few records of a large type in time proportional to their number.
func keysOf(engine read.Engine, typeName string, fields []string, ordinals []uint64) (*index.UniqueKey, error) {
	i := slices.IndexFunc(engine.Types, func(t read.TypeState) bool { return t.Schema.Name == typeName })
	if i < 0 || engine.Types[i].Object == nil {
		return nil, fmt.Errorf("object type %s not found", typeName)
	}
	view := *engine.Types[i].Object
	view.Populated = ordinals
	engine.Types = slices.Clone(engine.Types)
	engine.Types[i].Object = &view
	return index.NewUniqueKey(engine, typeName, fields...)
}

// andNot returns the bits of a that are not set in b.
func andNot(a, b []uint64) []uint64 {
	out := make([]uint64, len(a))
	for w := range a {
		out[w] = a[w]
		if w < len(b) {
			out[w] &^= b[w]
		}
	}
	return out
}

// isSet reports whether bit o of words is set.
func isSet(words []uint64, o int32) bool {
	w := uint(o) >> 6
	return o >= 0 && w < uint(len(words)) && words[w]>>(uint(o)&63)&1 != 0
}

// count returns the number of bits set.
func count(words []uint64) int {
	n := 0
	for _, w := range words {
		n += bits.OnesCount64(w)
	}
	return n
}

// keyString encodes a key's values so that equal keys encode alike, as
// Java's List<Object>.equals compares them: by type and value.
func keyString(key []any) string {
	var sb strings.Builder
	for _, v := range key {
		fmt.Fprintf(&sb, "%T:", v)
		switch x := v.(type) {
		case string:
			sb.WriteString(strconv.Quote(x))
		case []byte:
			sb.WriteString(strconv.Quote(string(x)))
		default:
			fmt.Fprintf(&sb, "%v", x)
		}
		sb.WriteByte(0)
	}
	return sb.String()
}
