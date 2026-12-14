// SPDX-License-Identifier: Apache-2.0

package history

import (
	"strconv"
	"strings"

	"github.com/shadow-technologies/hollow-native/go/internal/keypath"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// byKey matches records by primary key. A unique index lookup returns
// only one ordinal for a duplicated key, and its RecordKey represents both
// null and NaN as nil. Compare the stored values and consume each matching
// ordinal once. A path that cannot be read forces content matching.
func (d *differ) byKey(change *TypeChange, b, a read.TypeState, key []string) bool {
	before := bindKey(d.before.engine, d.typeName, key)
	after := bindKey(d.after.engine, d.typeName, key)
	if before == nil || after == nil {
		return false
	}
	first := make(map[string]int32, a.Object.PopulatedCount())
	// Only duplicate keys need a queue.
	rest := make(map[string][]int32)
	for oa := range a.Object.Ordinals() {
		k, ok := after.read(oa)
		if !ok {
			return false
		}
		if _, exists := first[k]; exists {
			rest[k] = append(rest[k], oa)
		} else {
			first[k] = oa
		}
	}
	for ob := range b.Object.Ordinals() {
		k, ok := before.read(ob)
		if !ok {
			return false
		}
		oa, found := first[k]
		if !found {
			change.Removed = append(change.Removed, ob)
			continue
		}
		if queue := rest[k]; len(queue) != 0 {
			first[k], rest[k] = queue[0], queue[1:]
		} else {
			delete(first, k)
		}
		if fields := d.changedFields(b, ob, a, oa); len(fields) > 0 {
			change.Modified = append(change.Modified, ModifiedRecord{Before: ob, After: oa, Fields: fields})
		}
	}
	for k, oa := range first {
		change.Added = append(change.Added, oa)
		change.Added = append(change.Added, rest[k]...)
	}
	return true
}

type keyStep struct {
	object *read.ObjectState
	field  int
}

type boundKey [][]keyStep

func bindKey(engine read.Engine, name string, paths []string) boundKey {
	lookup := func(name string) (schema.Schema, bool) {
		t, ok := engine.Type(name)
		return t.Schema, ok
	}
	key := make(boundKey, len(paths))
	for i, path := range paths {
		steps, _, err := keypath.Resolve(lookup, name, path)
		if err != nil {
			return nil
		}
		for _, step := range steps {
			t, ok := engine.Type(step.Type)
			if !ok || t.Object == nil {
				return nil
			}
			key[i] = append(key[i], keyStep{t.Object, step.Field})
		}
	}
	return key
}

func (key boundKey) read(ordinal int32) (string, bool) {
	var out strings.Builder
	for _, path := range key {
		o := ordinal
		for _, step := range path[:len(path)-1] {
			next, ok := step.object.ReadOrdinalByIndex(o, step.field)
			if !ok {
				return "", false
			}
			o = next
		}
		last := path[len(path)-1]
		if !last.object.IsPopulated(o) {
			return "", false
		}
		var part string
		if last.object.Schema.Fields[last.field].Type == schema.Reference {
			// A trailing ! stops key expansion at the ordinal.
			part = nullValue
			if ref, ok := last.object.ReadOrdinalByIndex(o, last.field); ok {
				part = "@" + strconv.FormatInt(int64(ref), 10)
			}
		} else {
			part = scalar(last.object, o, last.field)
		}
		if len(key) == 1 {
			return part, true
		}
		// Scalar strings are quoted and bytes are hex, so a zero byte
		// separates components unambiguously.
		out.WriteString(part)
		out.WriteByte(0)
	}
	return out.String(), true
}
