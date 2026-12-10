// SPDX-License-Identifier: Apache-2.0

package history

import (
	"cmp"
	"crypto/sha256"
	"encoding/hex"
	"fmt"
	"math"
	"slices"
	"strconv"
	"strings"

	"github.com/shadow-technologies/hollow-native/go/index"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// TypeChange is how the records of one object type differ between two
// states.
//
// Records are matched by primary key, as Java's HollowDiff matches them:
// the record of each key in the before state is paired with the record of
// the same key in the after state. That works for any two states, of one
// delta chain or of two different ones, because ordinals are not compared.
// A type without a primary key (in either state's schema) is matched by
// content instead: a record with an identical record (compared deeply,
// following references) on the other side is unchanged, and any other
// record is Removed or Added; such a type has no Modified records, since
// nothing identifies a changed record across the two states.
type TypeChange struct {
	// Type is the object type compared.
	Type string
	// MatchedBy is the primary key the records were matched by, nil when
	// they were matched by content.
	MatchedBy []string `json:",omitempty"`
	// Added lists the ordinals, in the after state, of records whose key
	// the before state does not have, in ascending order.
	Added []int32
	// Removed lists the ordinals, in the before state, of records whose key
	// the after state does not have, in ascending order.
	Removed []int32
	// Modified lists the matched records that differ, by before ordinal.
	Modified []ModifiedRecord
}

// ModifiedRecord is a record whose key is in both states with different
// contents.
type ModifiedRecord struct {
	// Before and After are the record's ordinals in the two states.
	Before, After int32
	// Fields names the fields whose values differ, compared deeply (a
	// reference differs when the records it references differ, whatever
	// their ordinals), in the after state's field order, followed by fields
	// only the before state's schema has.
	Fields []string
}

// Changed reports whether the type differs between the two states.
func (c TypeChange) Changed() bool {
	return len(c.Added) != 0 || len(c.Removed) != 0 || len(c.Modified) != 0
}

// DiffObjects compares the records of object type typeName between two
// states (see TypeChange). A type that only one of the states has is
// compared with no records: all of its records are Added or Removed. It is
// an error when neither state has typeName as an object type.
func DiffObjects(before, after read.Engine, typeName string) (TypeChange, error) {
	b, bok := before.Type(typeName)
	a, aok := after.Type(typeName)
	bok = bok && b.Object != nil
	aok = aok && a.Object != nil
	if !bok && !aok {
		return TypeChange{}, fmt.Errorf("history: neither state has an object type %s", typeName)
	}
	d := differ{before: newRenderer(before), after: newRenderer(after), typeName: typeName}
	change := TypeChange{Type: typeName}
	switch {
	case !bok:
		change.Added = slices.Collect(a.Object.Ordinals())
	case !aok:
		change.Removed = slices.Collect(b.Object.Ordinals())
	default:
		key := primaryKey(a.Schema, b.Schema)
		if len(key) > 0 && d.byKey(&change, b, a, key) {
			change.MatchedBy = key
		} else {
			change = TypeChange{Type: typeName}
			d.byContent(&change, b, a)
		}
	}
	slices.Sort(change.Added)
	slices.Sort(change.Removed)
	slices.SortFunc(change.Modified, func(x, y ModifiedRecord) int { return cmp.Compare(x.Before, y.Before) })
	return change, nil
}

// primaryKey returns the primary key records are matched by: the after
// state's, or the before state's when only it declares one.
func primaryKey(after, before schema.Schema) []string {
	if len(after.PrimaryKey) > 0 {
		return after.PrimaryKey
	}
	return before.PrimaryKey
}

type differ struct {
	before, after *renderer
	typeName      string
}

// byKey matches records by primary key. It reports false, leaving change
// to be recomputed, when the key cannot be indexed in both states.
func (d *differ) byKey(change *TypeChange, b, a read.TypeState, key []string) bool {
	bIdx, err := index.NewUniqueKey(d.before.engine, d.typeName, key...)
	if err != nil {
		return false
	}
	aIdx, err := index.NewUniqueKey(d.after.engine, d.typeName, key...)
	if err != nil {
		return false
	}
	matched := make(map[int32]bool)
	for ob := range b.Object.Ordinals() {
		k, ok := bIdx.RecordKey(ob)
		if !ok {
			change.Removed = append(change.Removed, ob)
			continue
		}
		oa, found := aIdx.Find(k...)
		if !found || matched[oa] {
			change.Removed = append(change.Removed, ob)
			continue
		}
		matched[oa] = true
		if fields := d.changedFields(b, ob, a, oa); len(fields) > 0 {
			change.Modified = append(change.Modified, ModifiedRecord{Before: ob, After: oa, Fields: fields})
		}
	}
	for oa := range a.Object.Ordinals() {
		if !matched[oa] {
			change.Added = append(change.Added, oa)
		}
	}
	return true
}

// byContent matches records with identical contents.
func (d *differ) byContent(change *TypeChange, b, a read.TypeState) {
	unmatched := map[string][]int32{}
	for ob := range b.Object.Ordinals() {
		k := d.before.digest(d.typeName, ob)
		unmatched[k] = append(unmatched[k], ob)
	}
	for oa := range a.Object.Ordinals() {
		k := d.after.digest(d.typeName, oa)
		if rest := unmatched[k]; len(rest) > 0 {
			unmatched[k] = rest[1:]
			continue
		}
		change.Added = append(change.Added, oa)
	}
	for _, rest := range unmatched {
		change.Removed = append(change.Removed, rest...)
	}
}

// changedFields compares two records field by field, by name.
func (d *differ) changedFields(b read.TypeState, ob int32, a read.TypeState, oa int32) []string {
	var changed []string
	seen := map[string]bool{}
	for _, f := range a.Schema.Fields {
		seen[f.Name] = true
		if d.after.field(a, oa, f.Name) != d.before.field(b, ob, f.Name) {
			changed = append(changed, f.Name)
		}
	}
	for _, f := range b.Schema.Fields {
		if !seen[f.Name] && d.before.field(b, ob, f.Name) != nullValue {
			changed = append(changed, f.Name)
		}
	}
	return changed
}

const nullValue = "~"

// renderer renders records canonically, independently of ordinals: a
// reference as the digest of the record it references, sets and maps in
// sorted order. Equal renderings are equal records.
type renderer struct {
	engine read.Engine
	memo   map[string]map[int32]string
}

func newRenderer(engine read.Engine) *renderer {
	return &renderer{engine: engine, memo: map[string]map[int32]string{}}
}

// digest returns a fixed-size identifier of a record's contents.
func (r *renderer) digest(typeName string, ordinal int32) string {
	m := r.memo[typeName]
	if m == nil {
		m = map[int32]string{}
		r.memo[typeName] = m
	}
	if d, ok := m[ordinal]; ok {
		return d
	}
	sum := sha256.Sum256([]byte(r.render(typeName, ordinal)))
	d := hex.EncodeToString(sum[:16])
	m[ordinal] = d
	return d
}

func (r *renderer) render(typeName string, ordinal int32) string {
	t, ok := r.engine.Type(typeName)
	if !ok {
		return "?" + typeName
	}
	var parts []string
	switch {
	case t.Object != nil:
		for _, f := range t.Schema.Fields {
			parts = append(parts, f.Name+"="+r.field(t, ordinal, f.Name))
		}
		return "(" + strings.Join(parts, ",") + ")"
	case t.List != nil:
		for e := range t.List.Values(ordinal) {
			parts = append(parts, r.digest(t.Schema.Element, e))
		}
		return "[" + strings.Join(parts, ",") + "]"
	case t.Set != nil:
		for e := range t.Set.Values(ordinal) {
			parts = append(parts, r.digest(t.Schema.Element, e))
		}
		slices.Sort(parts)
		return "{" + strings.Join(parts, ",") + "}"
	case t.Map != nil:
		for k, v := range t.Map.All(ordinal) {
			parts = append(parts, r.digest(t.Schema.Key, k)+"="+r.digest(t.Schema.Value, v))
		}
		slices.Sort(parts)
		return "{" + strings.Join(parts, ",") + "}"
	}
	return "?"
}

// field renders one field of an object record; nullValue when the field is
// null or the type has no such field.
func (r *renderer) field(t read.TypeState, ordinal int32, name string) string {
	obj := t.Object
	i := obj.FieldIndex(name)
	if i < 0 {
		return nullValue
	}
	f := t.Schema.Fields[i]
	switch f.Type {
	case schema.Reference:
		if o, ok := obj.ReadOrdinalByIndex(ordinal, i); ok {
			return "@" + r.digest(f.ReferencedType, o)
		}
	case schema.Int:
		if v, ok := obj.ReadIntByIndex(ordinal, i); ok {
			return strconv.FormatInt(int64(v), 10)
		}
	case schema.Long:
		if v, ok := obj.ReadLongByIndex(ordinal, i); ok {
			return strconv.FormatInt(v, 10)
		}
	case schema.Boolean:
		if v, ok := obj.ReadBoolByIndex(ordinal, i); ok {
			return strconv.FormatBool(v)
		}
	case schema.Float:
		if v, ok := obj.ReadFloatByIndex(ordinal, i); ok {
			return "f" + strconv.FormatUint(uint64(math.Float32bits(v)), 16)
		}
	case schema.Double:
		if v, ok := obj.ReadDoubleByIndex(ordinal, i); ok {
			return "d" + strconv.FormatUint(math.Float64bits(v), 16)
		}
	case schema.String:
		if v, ok := obj.ReadStringByIndex(ordinal, i); ok {
			return strconv.Quote(v)
		}
	case schema.Bytes:
		if v, ok := obj.ReadBytesByIndex(ordinal, i); ok {
			return "x" + hex.EncodeToString(v)
		}
	}
	return nullValue
}
