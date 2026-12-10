// SPDX-License-Identifier: Apache-2.0

package index

import (
	"encoding/hex"
	"fmt"
	"math"
	"net/url"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"
)

// The edge fixture's expectations come from Java. testdata/IndexProbe.java.txt
// is a small program that answers a query script with Java's
// HollowPrimaryKeyIndex and HollowHashIndex; its answers for the script
// below, on the fixture's snapshot, are testdata/java-edge-probe.golden. To
// regenerate them, with the parity driver built (parity/java/build.sh):
//
//	INDEX_PROBE_DIR=/some/dir go test ./index -run TestWriteJavaProbeInputs
//	cp index/testdata/IndexProbe.java.txt /some/src/IndexProbe.java
//	javac -cp $JAR -d /some/classes /some/src/IndexProbe.java
//	java -cp $JAR:/some/classes IndexProbe /some/dir   # writes java.out
//
// where JAR is parity/build/hollow-parity-java.jar.

// TestWriteJavaProbeInputs writes the edge fixture's snapshot, the query
// script, and the Go indexes' answers to $INDEX_PROBE_DIR.
func TestWriteJavaProbeInputs(t *testing.T) {
	dir := os.Getenv("INDEX_PROBE_DIR")
	if dir == "" {
		t.Skip("INDEX_PROBE_DIR not set")
	}
	fx := newEdgeFixture(t)
	if err := os.WriteFile(filepath.Join(dir, "snapshot.bin"), fx.blob, 0o644); err != nil {
		t.Fatal(err)
	}
	script := probeScript(fx)
	if err := os.WriteFile(filepath.Join(dir, "queries.txt"), []byte(script), 0o644); err != nil {
		t.Fatal(err)
	}
	out := runProbe(t, fx, script)
	if err := os.WriteFile(filepath.Join(dir, "go.out"), []byte(out), 0o644); err != nil {
		t.Fatal(err)
	}
}

func f32(v float32) string { return fmt.Sprintf("float:%08x", math.Float32bits(v)) }
func f64(v float64) string { return fmt.Sprintf("double:%016x", math.Float64bits(v)) }
func str(v string) string  { return "string:" + url.QueryEscape(v) }
func i32(v int32) string   { return fmt.Sprintf("int:%d", v) }
func i64(v int64) string   { return fmt.Sprintf("long:%d", v) }

func probeScript(fx *edgeFixture) string {
	var b strings.Builder
	line := func(parts ...string) { b.WriteString(strings.Join(parts, " ") + "\n") }
	pk := func(typ, fields string, keys ...[]string) {
		line("pk", typ, fields)
		for _, k := range keys {
			line(append([]string{"key"}, k...)...)
		}
		line("dups")
	}
	k := func(v ...string) []string { return v }
	negZero32 := float32(math.Copysign(0, -1))
	nan32 := float32(math.NaN())
	pk("Rec", "id", k(i64(0)), k(i64(1)), k(i64(4)), k(i64(99)), k(i64(-1)), k("null"))
	pk("Rec", "i", k(i32(1)), k(i32(math.MinInt32)), k(i32(0)), k(i32(7)), k(i32(5)), k("null"))
	pk("Rec", "l", k(i64(10)), k(i64(math.MinInt64)), k(i64(0)))
	pk("Rec", "f", k(f32(1.5)), k(f32(negZero32)), k(f32(0)), k(f32(nan32)), k("null"))
	pk("Rec", "d", k(f64(2.5)), k(f64(math.Copysign(0, -1))), k(f64(0)), k(f64(math.NaN())))
	pk("Rec", "b", k("bool:true"), k("bool:false"), k("null"))
	pk("Rec", "s", k(str("a")), k(str("héllo")), k(str("")), k("null"), k(str("zzz")))
	pk("Rec", "by", k("bytes:01"), k("bytes:"), k("bytes:02"))
	pk("Rec", "name")
	pk("Rec", "name!", k(i32(fx.strings["alice"])), k(i32(-1)), k(i32(fx.strings["bob"])))
	pk("Rec", "name.value")
	pk("Rec", "two")
	pk("Rec", "tags")
	pk("Rec", "nosuch")
	pk("Rec", "s.x")
	pk("Rec", "i,s", k(i32(1), str("a")), k(i32(1), str("héllo")), k(i32(1), str("zzz")), k(i32(1)))
	pk("Rec", "b,i", k("bool:true", i32(1)), k("null", i32(math.MinInt32)))
	pk("Holder", "box", k(i32(1)), k(i32(2)), k(i32(3)))
	pk("Holder", "box!", k(i32(fx.boxes[1])), k(i32(fx.boxes[2])))
	pk("Holder", "kd", k(str("k1")), k(str("k2")), k(str("k3")))
	pk("Holder", "name", k(str("alice")), k(str("carol")))
	pk("Holder", "name.value,kd", k(str("alice"), str("k1")), k(str("carol"), str("k1")))
	pk("Empty", "x", k(i32(0)))
	pk("Rec", "<empty>", k(i64(4)))
	pk("Holder", "<empty>", k(i32(1)))
	pk("Rec", "i,<empty>", k(i32(1), i64(0)))
	for _, o := range append(append([]int32{}, fx.recs...), 99) {
		line("pkrk", "Rec", "id,i,l,f,d,b,s,by,name!", strconv.Itoa(int(o)))
	}

	hash := func(typ, sel, match string, keys ...[]string) {
		if sel == "" {
			sel = "<root>"
		}
		line("hash", typ, sel, match)
		for _, k := range keys {
			line(append([]string{"key"}, k...)...)
		}
	}
	hash("Rec", "", "i", k(i32(1)), k(i32(math.MinInt32)), k(i32(0)), k("null"), k(i64(1)))
	hash("Rec", "", "l", k(i64(10)), k(i64(math.MinInt64)))
	hash("Rec", "", "f", k(f32(1.5)), k(f32(nan32)), k(f32(0)), k(f32(negZero32)))
	hash("Rec", "", "d", k(f64(math.NaN())), k(f64(0)), k(f64(math.Copysign(0, -1))))
	hash("Rec", "", "b", k("bool:true"), k("bool:false"), k("null"))
	hash("Rec", "", "s", k(str("a")), k(str("")), k(str("héllo")), k("null"))
	hash("Rec", "", "by", k("bytes:01"), k("bytes:"))
	hash("Rec", "", "id", k(i64(4)), k(i64(-1)))
	hash("Rec", "", "name.value", k(str("alice")), k(str("carol")), k(str("nobody")))
	hash("Rec", "", "name", k(i32(fx.strings["alice"])), k(i32(-1)))
	hash("Rec", "", "box.n", k(i32(1)), k(i32(2)))
	hash("Rec", "", "kd.code", k(str("k1")))
	hash("Rec", "", "tags.element.label.value", k(str("alice")), k(str("bob")), k(str("carol")), k(str("zed")))
	hash("Rec", "", "tags.element.weight", k(i32(1)), k(i32(4)), k(i32(3)))
	hash("Rec", "", "tags.element.label", k(i32(fx.strings["alice"])), k(i32(-1)))
	hash("Rec", "", "tags.element", k(i32(fx.tags["alice/1"])), k(i32(fx.tags["null/4"])))
	hash("Rec", "", "tags.element.label.value,tags.element.weight", k(str("alice"), i32(2)), k(str("bob"), i32(2)), k(str("carol"), i32(3)), k(str("alice"), i32(1)))
	hash("Rec", "", "tags.element.weight,tagset.element.weight", k(i32(1), i32(1)), k(i32(2), i32(1)), k(i32(1), i32(2)), k(i32(3), i32(2)))
	hash("Rec", "", "tagset.element.label.value", k(str("alice")), k(str("bob")), k(str("carol")))
	hash("Rec", "", "m.key.value", k(str("x")), k(str("y")))
	hash("Rec", "", "m.value.weight", k(i32(1)), k(i32(2)))
	hash("Rec", "", "m.key.value,m.value.weight", k(str("x"), i32(2)), k(str("x"), i32(1)), k(str("y"), i32(2)), k(str("y"), i32(1)))
	hash("Rec", "", "i,s", k(i32(1), str("a")), k(i32(1), str("héllo")))
	hash("Rec", "", "i,tags.element.weight", k(i32(1), i32(1)), k(i32(1), i32(2)))
	hash("Rec", "", "", k(i32(2)), k(i32(0)))
	hash("Rec", "tags.element", "tags.element.weight", k(i32(1)), k(i32(2)), k(i32(4)))
	hash("Rec", "tags.element.label", "i", k(i32(1)), k(i32(0)))
	hash("Rec", "tags.element.label.value", "i", k(i32(1)))
	hash("Rec", "name.value", "i", k(i32(1)), k(i32(7)))
	hash("Rec", "box", "b", k("bool:true"), k("bool:false"))
	hash("Rec", "name", "s", k(str("a")))
	hash("Rec", "tags", "tags.element.weight", k(i32(1)), k(i32(3)))
	hash("Rec", "m.value", "m.key.value", k(str("x")), k(str("y")))
	hash("Rec", "kd.code", "i", k(i32(1)))
	hash("Rec", "tags.element", "m.key.value", k(str("x")))
	hash("Rec", "id", "i", k(i32(1)))
	hash("Rec", "m", "i", k(i32(1)), k(i32(0)))
	hash("Rec", "two", "i", k(i32(1)))
	hash("Holder", "kd", "kd.code", k(str("k1")))
	hash("Empty", "", "x", k(i32(0)))
	hash("Rec", "", "nosuch")
	hash("Rec", "", "s.x")
	hash("Rec", "", "tags.foo")
	hash("Rec", "nosuch", "i")
	return b.String()
}

// parseProbeValue converts a typed probe value to a Go lookup value.
func parseProbeValue(s string) any {
	if s == "null" {
		return nil
	}
	kind, v, _ := strings.Cut(s, ":")
	switch kind {
	case "int":
		n, _ := strconv.ParseInt(v, 10, 32)
		return int32(n)
	case "long":
		n, _ := strconv.ParseInt(v, 10, 64)
		return n
	case "float":
		n, _ := strconv.ParseUint(v, 16, 32)
		return math.Float32frombits(uint32(n))
	case "double":
		n, _ := strconv.ParseUint(v, 16, 64)
		return math.Float64frombits(n)
	case "bool":
		return v == "true"
	case "string":
		u, _ := url.QueryUnescape(v)
		return u
	case "bytes":
		b, _ := hex.DecodeString(v)
		return b
	}
	panic("bad probe value " + s)
}

// formatProbeValue renders a record key value as the Java probe does.
func formatProbeValue(v any) string {
	switch t := v.(type) {
	case nil:
		return "null"
	case int32:
		return i32(t)
	case int64:
		return i64(t)
	case float32:
		return f32(t)
	case float64:
		return f64(t)
	case bool:
		return "bool:" + strconv.FormatBool(t)
	case string:
		return str(t)
	case []byte:
		return "bytes:" + hex.EncodeToString(t)
	}
	return fmt.Sprintf("?%T", v)
}

func formatKey(key []any) string {
	parts := make([]string, len(key))
	for i, v := range key {
		parts[i] = formatProbeValue(v)
	}
	return strings.Join(parts, " ")
}

func runProbe(t *testing.T, fx *edgeFixture, script string) string {
	var b strings.Builder
	var unique *UniqueKey
	var hash *HashIndex
	for _, ln := range strings.Split(strings.TrimSpace(script), "\n") {
		parts := strings.Fields(ln)
		ln = strings.Join(parts, " ")
		switch parts[0] {
		case "pk", "pkrk":
			unique, hash = nil, nil
			idx, err := NewUniqueKey(fx.engine, parts[1], strings.Split(strings.ReplaceAll(parts[2], "<empty>", ""), ",")...)
			if parts[0] == "pkrk" {
				o, _ := strconv.Atoi(parts[3])
				if err != nil {
					fmt.Fprintf(&b, "%s -> index error\n", ln)
					continue
				}
				key, ok := idx.RecordKey(int32(o))
				if !ok {
					fmt.Fprintf(&b, "%s -> none\n", ln)
				} else {
					fmt.Fprintf(&b, "%s -> %s\n", ln, formatKey(key))
				}
				continue
			}
			if err != nil {
				fmt.Fprintf(&b, "%s -> index error\n", ln)
				continue
			}
			unique = idx
			fmt.Fprintf(&b, "%s -> index ok\n", ln)
		case "hash":
			unique, hash = nil, nil
			sel := parts[2]
			if sel == "<root>" {
				sel = ""
			}
			match := []string{""}
			if len(parts) > 3 {
				match = strings.Split(parts[3], ",")
			}
			idx, err := NewHashIndex(fx.engine, parts[1], sel, match...)
			if err != nil {
				fmt.Fprintf(&b, "%s -> index error\n", ln)
				continue
			}
			hash = idx
			fmt.Fprintf(&b, "%s -> index ok\n", ln)
		case "key":
			vals := make([]any, len(parts)-1)
			for i, p := range parts[1:] {
				vals[i] = parseProbeValue(p)
			}
			switch {
			case unique != nil:
				o, ok := unique.Find(vals...)
				if !ok {
					o = -1
				}
				fmt.Fprintf(&b, "%s -> %d\n", ln, o)
			case hash != nil:
				got := hash.FindOrdinals(vals...)
				s := make([]string, len(got))
				for i, o := range got {
					s[i] = strconv.Itoa(int(o))
				}
				fmt.Fprintf(&b, "%s -> [%s]\n", ln, strings.Join(s, ","))
			default:
				fmt.Fprintf(&b, "%s -> no index\n", ln)
			}
		case "dups":
			if unique == nil {
				fmt.Fprintf(&b, "dups -> no index\n")
				continue
			}
			var lines []string
			for _, d := range unique.DuplicateKeys(0) {
				lines = append(lines, fmt.Sprintf("dup %d %s", d.Count, formatKey(d.Key)))
			}
			slices.Sort(lines)
			fmt.Fprintf(&b, "dups -> %t %s\n", unique.ContainsDuplicates(), strings.Join(lines, " | "))
		}
	}
	return b.String()
}

// TestIndexesMatchJavaOnEdgeCases answers the probe script with the Go
// indexes and compares with Java's answers. The differences allowed are
// deliberate:
//   - where Java throws on a lookup (a null key it cannot hash, or a key of
//     the wrong boxed type), Go finds nothing, or (for another integer or
//     float type) converts the key;
//   - where Java fails to build an index, Go returns an error;
//   - Java's duplicate scan can report one key twice, with different counts
//     (it does not skip records it has already counted, and splits runs of
//     buckets that wrap around the table): Go reports each key once, with
//     its count.
func TestIndexesMatchJavaOnEdgeCases(t *testing.T) {
	golden, err := os.ReadFile(filepath.Join("testdata", "java-edge-probe.golden"))
	if err != nil {
		t.Fatal(err)
	}
	fx := newEdgeFixture(t)
	want := strings.Split(strings.TrimSpace(string(golden)), "\n")
	got := strings.Split(strings.TrimSpace(runProbe(t, fx, probeScript(fx))), "\n")
	if len(got) != len(want) {
		t.Fatalf("%d answers, Java gave %d", len(got), len(want))
	}
	for n := range want {
		if got[n] != want[n] && !allowedDifference(want[n], got[n]) {
			t.Errorf("line %d:\n Java %s\n Go   %s", n+1, want[n], got[n])
		}
	}
}

func allowedDifference(java, gotLine string) bool {
	jq, ja, _ := strings.Cut(java, " -> ")
	gq, ga, _ := strings.Cut(gotLine, " -> ")
	if jq != gq {
		return false
	}
	switch {
	case ja == "error NullPointerException", ja == "error IllegalArgumentException":
		return ga == "-1" || ga == "[]"
	case ja == "error ClassCastException":
		return true
	case strings.HasPrefix(ja, "index error"):
		return ga == "index error"
	case jq == "dups":
		return sameDuplicates(ja, ga)
	}
	return false
}

// sameDuplicates compares duplicate reports, folding keys Java reports more
// than once into one with the highest count.
func sameDuplicates(java, gotDups string) bool {
	parse := func(s string) (string, map[string]int) {
		flag, rest, _ := strings.Cut(s, " ")
		keys := map[string]int{}
		for _, d := range strings.Split(rest, " | ") {
			if d = strings.TrimSpace(d); d == "" {
				continue
			}
			parts := strings.SplitN(d, " ", 3)
			count, _ := strconv.Atoi(parts[1])
			keys[parts[2]] = max(keys[parts[2]], count)
		}
		return flag, keys
	}
	jf, jk := parse(java)
	gf, gk := parse(gotDups)
	if jf != gf || len(jk) != len(gk) {
		return false
	}
	for k, c := range jk {
		if gk[k] != c {
			return false
		}
	}
	return true
}
