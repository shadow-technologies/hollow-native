// SPDX-License-Identifier: Apache-2.0

package validation_test

import (
	"bytes"
	"context"
	"fmt"
	"maps"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync/atomic"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/producer"
	"github.com/shadow-technologies/hollow-native/go/producer/validation"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// The validators' results are compared with Java's: testdata/probe-script.txt
// is a list of scenarios, testdata/ValidatorProbe.java.txt runs them with
// Java's validators, and testdata/java-probe.golden is its output. To
// regenerate the golden file, with the parity driver built
// (parity/java/build.sh prints the jar's path as $JAR):
//
//	cp testdata/ValidatorProbe.java.txt /some/src/ValidatorProbe.java
//	javac -cp $JAR -d /some/classes /some/src/ValidatorProbe.java
//	java -cp $JAR:/some/classes ValidatorProbe testdata/probe-script.txt > testdata/java-probe.golden
//
// Set VALIDATION_PROBE_OUT to a file to write the Go output there.

// VarianceRecord and TypeA are declared with the tests that use them.

func TestValidatorsMatchJava(t *testing.T) {
	script, err := os.ReadFile(filepath.Join("testdata", "probe-script.txt"))
	if err != nil {
		t.Fatal(err)
	}
	golden, err := os.ReadFile(filepath.Join("testdata", "java-probe.golden"))
	if err != nil {
		t.Fatal(err)
	}
	got := runProbeScript(t, string(script))
	if out := os.Getenv("VALIDATION_PROBE_OUT"); out != "" {
		if err := os.WriteFile(out, []byte(got), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	want := strings.Split(strings.TrimRight(string(golden), "\n"), "\n")
	lines := strings.Split(strings.TrimRight(got, "\n"), "\n")
	if len(lines) != len(want) {
		t.Errorf("%d lines, Java printed %d", len(lines), len(want))
	}
	for n := range min(len(lines), len(want)) {
		if lines[n] != want[n] && !allowedProbeDifference(want[n], lines[n]) {
			t.Errorf("line %d:\n Java %s\n Go   %s", n+1, want[n], lines[n])
		}
	}
}

// allowedProbeDifference accepts two deliberate differences.
//
// Java's duplicate scan can report a key twice, with partial counts, where
// Go's reports it once with its full count (see package index). The two
// then agree on the keys and on the largest count of each.
//
// Where a Java validator fails by accident of the JVM, unboxing a null key
// value (a NullPointerException, without a message on JDK 11) or reading
// the record at ordinal -1 behind a null reference, Go's errs with a message
// that says what is wrong. The two then agree on the result type, the name
// and the details.
func allowedProbeDifference(java, goLine string) bool {
	if strings.HasPrefix(java, "  ERROR ") && strings.HasPrefix(goLine, "  ERROR ") {
		jf, gf := strings.Split(java, " | "), strings.Split(goLine, " | ")
		return len(jf) == 3 && len(gf) == 3 && jf[0] == gf[0] && jf[2] == gf[2] &&
			(jf[1] == "null" || strings.HasPrefix(jf[1], "Index -1 out of bounds"))
	}
	const prefix = "Duplicate IDs are: "
	ji, gi := strings.Index(java, prefix), strings.Index(goLine, prefix)
	if ji < 0 || gi < 0 || java[:ji] != goLine[:gi] {
		return false
	}
	keys := func(s string) map[string]int {
		list, _, _ := strings.Cut(s, " ... (")
		out := map[string]int{}
		for _, k := range strings.Split(list, "), ") {
			key, c, _ := strings.Cut(strings.TrimSuffix(k, ")"), " (count=")
			n, _ := strconv.Atoi(c)
			out[key] = max(out[key], n)
		}
		return out
	}
	return maps.Equal(keys(java[ji+len(prefix):]), keys(goLine[gi+len(prefix):]))
}

func runProbeScript(t *testing.T, script string) string {
	var out strings.Builder
	var (
		kind        string
		incremental atomic.Bool
		threshold   *float32
		minCount    *int
		other       = &toggleValidator{}
		validators  []producer.Validator
		pub         *producer.InMemoryPublisher
		p           *producer.Producer
		results     []producer.ValidationResult
	)
	newProducer := func() {
		pub = producer.NewInMemoryPublisher()
		var v atomic.Int64
		opts := []producer.Option{
			producer.WithBlobStager(producer.NewInMemoryBlobStager()),
			producer.WithVersionMinter(producer.VersionMinterFunc(func() int64 { return v.Add(1) })),
			producer.WithListener(statusRecorder(&results)),
			producer.WithValidator(validators...),
		}
		var err error
		if p, err = producer.New(pub, opts...); err != nil {
			t.Fatal(err)
		}
		// The kinds with nullable keys declare their data model up front.
		if model := probeModel(kind); model != nil {
			if err := p.InitializeDataModel(model...); err != nil {
				t.Fatal(err)
			}
		}
	}
	for _, line := range strings.Split(script, "\n") {
		line = strings.TrimSpace(line)
		if line == "" {
			continue
		}
		f := strings.Split(line, " ")
		out.WriteString("> " + line + "\n")
		switch f[0] {
		case "#":
		case "new":
			kind = f[1]
			incremental.Store(true)
			other.fail.Store(false)
			var v producer.Validator
			switch kind {
			case "ddd":
				v = dddFor(t)
			case "ddd-inc":
				v = dddFor(t, validation.WithIncremental(incremental.Load))
			case "ddd-name":
				v = validation.NewDuplicateDataDetectionValidator("TypeWithPrimaryKey", validation.WithFieldPaths("name"))
			case "ddd-missing":
				v = validation.NewDuplicateDataDetectionValidator("Missing")
			case "variance":
				x, _ := strconv.ParseFloat(f[2], 32)
				pct := float32(x)
				threshold = &pct
				var err error
				v, err = validation.NewDynamicRecordCountVarianceValidator("VarianceRecord", func() (float32, bool) {
					if threshold == nil {
						return 0, false
					}
					return *threshold, true
				})
				if err != nil {
					t.Fatal(err)
				}
			case "ddd-null":
				v = validation.NewDuplicateDataDetectionValidator("NullableKey", validation.WithIncremental(incremental.Load))
			case "ddd-null-name":
				v = validation.NewDuplicateDataDetectionValidator("NullableKey", validation.WithFieldPaths("name"), validation.WithIncremental(incremental.Load))
			case "ddd-null-ref":
				v = validation.NewDuplicateDataDetectionValidator("RefKey", validation.WithIncremental(incremental.Load))
			case "min":
				minCount = nil
				if n, err := strconv.Atoi(f[2]); err == nil {
					minCount = &n
				}
				v = validation.NewDynamicMinimumRecordCountValidator("TypeWithPrimaryKey", func() (int, bool) {
					if minCount == nil {
						return 0, false
					}
					return *minCount, true
				})
			case "min-missing":
				v = validation.NewMinimumRecordCountValidator("Missing", 0)
			case "nullpk-single":
				v = validation.NewNullPrimaryKeyFieldValidator("NullableKey")
			case "nullpk-multi":
				v = validation.NewNullPrimaryKeyFieldValidator("NullableMultiKey")
			case "nullpk-nested":
				v = validation.NewNullPrimaryKeyFieldValidator("NestedKey")
			case "nullpk-nokey":
				v = validation.NewNullPrimaryKeyFieldValidator("NestedValue")
			case "nullpk-missing":
				v = validation.NewNullPrimaryKeyFieldValidator("Missing")
			case "percent", "percent-null", "percent-nokey", "percent-missing":
				typeName, th := "VarianceRecord", validation.RecordCountPercentChangeThreshold{}
				threshold := func(s string) func() float32 {
					if s == "-" {
						return nil
					}
					x, _ := strconv.ParseFloat(s, 32)
					return func() float32 { return float32(x) }
				}
				if kind == "percent" {
					th.RemovedPercentageThreshold, th.AddedPercentageThreshold, th.UpdatedPercentageThreshold = threshold(f[2]), threshold(f[3]), threshold(f[4])
				} else {
					typeName = map[string]string{"percent-null": "NullableKey", "percent-nokey": "NestedValue", "percent-missing": "Missing"}[kind]
					th.AddedPercentageThreshold = threshold("0.5")
				}
				var err error
				if v, err = validation.NewRecordCountPercentChangeValidator(typeName, th); err != nil {
					t.Fatal(err)
				}
			case "modification-null":
				v = validation.NewObjectModificationValidator("NullableKey", func(old, new string) bool { return true },
					func(e read.Engine) read.Engine { return e }, func(read.Engine, int32) string { return "" })
			case "modification":
				v = modification(func(old, new string) bool { return len(old) <= len(new) })
			default:
				t.Fatalf("unknown kind %q", kind)
			}
			validators = []producer.Validator{v, other}
			newProducer()
		case "reuse":
			newProducer()
		case "init":
			var err error
			switch {
			case probeModel(kind) != nil:
				err = p.InitializeDataModel(probeModel(kind)...)
			case strings.HasPrefix(kind, "ddd"), strings.HasPrefix(kind, "min"):
				err = p.InitializeDataModelFromStructs(TypeWithPrimaryKey{})
			case kind == "variance", strings.HasPrefix(kind, "percent"):
				err = p.InitializeDataModelFromStructs(VarianceRecord{})
			default:
				err = p.InitializeDataModelFromStructs(TypeA{})
			}
			if err != nil {
				t.Fatal(err)
			}
		case "incremental":
			incremental.Store(f[1] == "on")
		case "other":
			other.fail.Store(f[1] == "fail")
		case "threshold":
			if kind == "min" {
				minCount = nil
				if n, err := strconv.Atoi(f[1]); err == nil {
					minCount = &n
				}
				continue
			}
			if f[1] == "null" {
				threshold = nil
			} else {
				x, _ := strconv.ParseFloat(f[1], 32)
				pct := float32(x)
				threshold = &pct
			}
		case "restore":
			version, _ := strconv.ParseInt(f[1], 10, 64)
			data, ok := pub.Snapshot(version)
			if !ok {
				t.Fatalf("no snapshot %d", version)
			}
			e, err := read.ReadSnapshot(bytes.NewReader(data))
			if err != nil {
				t.Fatal(err)
			}
			if err := p.RestoreState(version, &e); err != nil {
				t.Fatal(err)
			}
		case "range", "nulls", "cycle":
			switch f[0] {
			case "range":
				from, _ := strconv.Atoi(f[1])
				to, _ := strconv.Atoi(f[2])
				f = []string{"range"}
				for i := from; i <= to; i++ {
					f = append(f, fmt.Sprintf("%d:r%d:", i, i))
				}
			case "nulls":
				n, _ := strconv.Atoi(f[1])
				f = []string{"nulls"}
				for i := range n {
					f = append(f, fmt.Sprintf("~:n%d", i))
				}
			}
			results = nil
			v, err := p.RunCycle(context.Background(), func(s *producer.WriteState) error {
				for _, r := range f[1:] {
					parts := strings.Split(r, ":")
					if probeModel(kind) != nil {
						if err := addProbeRecord(s.Engine(), kind, parts); err != nil {
							return err
						}
						continue
					}
					id, _ := strconv.Atoi(parts[0])
					var rec any
					switch {
					case strings.HasPrefix(kind, "ddd"), strings.HasPrefix(kind, "min"):
						rec = TypeWithPrimaryKey{int32(id), parts[1]}
					case kind == "variance", strings.HasPrefix(kind, "percent"):
						rec = VarianceRecord{int32(id), parts[1], parts[2]}
					default:
						rec = TypeA{int32(id), parts[1], parts[2]}
					}
					if _, err := s.Add(rec); err != nil {
						return err
					}
				}
				return nil
			})
			if err != nil {
				out.WriteString("failed\n")
			} else {
				fmt.Fprintf(&out, "ok %d\n", v)
			}
			for _, r := range results {
				msg := r.Message
				if msg == "" {
					msg = "null"
				}
				var details []string
				for _, k := range slices.Sorted(maps.Keys(r.Details)) {
					details = append(details, k+"="+r.Details[k])
				}
				fmt.Fprintf(&out, "  %s %s | %s | {%s}\n", r.Type, r.Name, msg, strings.Join(details, ", "))
			}
		default:
			t.Fatalf("unknown command %q", line)
		}
	}
	return out.String()
}

// probeModel returns the data model of a kind with nullable keys, as Java's
// object mapper maps ValidatorProbe's classes (Go's struct mapping cannot
// declare a key path such as nested.id), or nil for the other kinds.
func probeModel(kind string) []schema.Schema {
	var text string
	switch {
	case kind == "ddd-null-ref":
		text = "RefKey @PrimaryKey(id) { Integer id; String name; }\nInteger { int value; }\nString { string value; }"
	case kind == "nullpk-multi":
		text = "NullableMultiKey @PrimaryKey(id, name) { int id; string name; }"
	case kind == "nullpk-nested", kind == "nullpk-nokey", kind == "percent-nokey":
		text = "NestedKey @PrimaryKey(nested.id) { NestedValue nested; }\nNestedValue { Integer id; }\nInteger { int value; }"
	case strings.HasPrefix(kind, "ddd-null"), strings.HasPrefix(kind, "nullpk"), kind == "percent-null", kind == "modification-null":
		text = "NullableKey @PrimaryKey(id) { int id; string name; }"
	default:
		return nil
	}
	model, err := schema.ParseAll(text)
	if err != nil {
		panic(err)
	}
	return model
}

// addProbeRecord adds a record of a kind with nullable keys: id:name, "~"
// for a null; for NestedKey a nested id, "~" for a null id and "-" for a
// null nested record.
func addProbeRecord(e *write.Engine, kind string, parts []string) error {
	intRef := func(s string) (any, error) {
		n, _ := strconv.Atoi(s)
		o, err := e.Add("Integer", write.Record{"value": int32(n)})
		return write.Ref(o), err
	}
	model := probeModel(kind)
	typeName := model[0].Name
	rec := write.Record{}
	switch typeName {
	case "NestedKey":
		if parts[0] != "-" {
			nested := write.Record{}
			if parts[0] != "~" {
				ref, err := intRef(parts[0])
				if err != nil {
					return err
				}
				nested["id"] = ref
			}
			o, err := e.Add("NestedValue", nested)
			if err != nil {
				return err
			}
			rec["nested"] = write.Ref(o)
		}
	case "RefKey":
		if parts[0] != "~" {
			ref, err := intRef(parts[0])
			if err != nil {
				return err
			}
			rec["id"] = ref
		}
		if parts[1] != "~" {
			o, err := e.AddString(parts[1])
			if err != nil {
				return err
			}
			rec["name"] = write.Ref(o)
		}
	default:
		if parts[0] != "~" {
			n, _ := strconv.Atoi(parts[0])
			rec["id"] = int32(n)
		}
		if parts[1] != "~" {
			rec["name"] = parts[1]
		}
	}
	_, err := e.Add(typeName, rec)
	return err
}
