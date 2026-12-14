// SPDX-License-Identifier: Apache-2.0

package godriver

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"go/format"
	"io/fs"
	"math"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/shadow-technologies/hollow-native/go/codegen"
	"github.com/shadow-technologies/hollow-native/go/consumer"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// The generated-API dump (dump --api generated). Generated code has to be
// compiled, so the driver generates the typed API of the data model the
// steps reach, together with a small program that reads every record through
// it, builds that program in a temporary module whose go.mod replaces this
// module with its source, and runs it with the dump command. Programs are
// cached per data model under the system temp directory (in
// hollow-parity-genapi), and entries unused for a day are deleted.

// RecordSource renders the records of one type of a state in the ordinal
// dump's record format, in ascending ordinal order, calling emit for each.
// It reports false for a type it does not know.
type RecordSource func(t read.TypeState, emit func(ordinal int32, record []byte)) bool

// GeneratedAPI is how a generated dump program reads a state: New reads a
// read state through a generated API created over it, Bind binds a
// generated API to a consumer and returns the current version's reader.
type GeneratedAPI struct {
	New  func(engine read.Engine) RecordSource
	Bind func(c *consumer.Consumer) func() RecordSource
}

// RunGeneratedDump runs the dump command (args are its flags and steps)
// reading ordinal dumps through api. It is the entry point of the generated
// dump programs.
func RunGeneratedDump(args []string, api GeneratedAPI) (err error) {
	defer func() {
		if r := recover(); r != nil {
			err = fmt.Errorf("panic: %v\n%s", r, panicSite())
		}
	}()
	a, err := parseArgs(args)
	if err != nil {
		return err
	}
	return dumpWith(a, &api)
}

// FieldOrder maps each field of a state's schema to the position of the
// same field in the generated API's field list, or -1.
func FieldOrder(s schema.Schema, apiFields []string) []int {
	order := make([]int, len(s.Fields))
	for i, f := range s.Fields {
		order[i] = -1
		for j, name := range apiFields {
			if name == f.Name {
				order[i] = j
				break
			}
		}
	}
	return order
}

// Append* render one field value in the ordinal dump format; ok=false is
// null.

func AppendInt(b []byte, v int32, ok bool) []byte {
	if !ok {
		return append(b, '~')
	}
	return strconv.AppendInt(b, int64(v), 10)
}

func AppendLong(b []byte, v int64, ok bool) []byte {
	if !ok {
		return append(b, '~')
	}
	return strconv.AppendInt(b, v, 10)
}

func AppendBool(b []byte, v bool, ok bool) []byte {
	if !ok {
		return append(b, '~')
	}
	return strconv.AppendBool(b, v)
}

func AppendFloat(b []byte, v float32, ok bool) []byte {
	if !ok {
		return append(b, '~')
	}
	return appendHex(append(b, 'f'), uint64(math.Float32bits(v)), 8)
}

func AppendDouble(b []byte, v float64, ok bool) []byte {
	if !ok {
		return append(b, '~')
	}
	return appendHex(append(b, 'd'), math.Float64bits(v), 16)
}

func AppendString(b []byte, v string, ok bool) []byte {
	if !ok {
		return append(b, '~')
	}
	return appendQuoted(b, v)
}

func AppendBytes(b []byte, v []byte, ok bool) []byte {
	if !ok {
		return append(b, '~')
	}
	b = append(b, 'x')
	for _, c := range v {
		b = appendHex(b, uint64(c), 2)
	}
	return b
}

// AppendRef renders a reference by the referenced ordinal.
func AppendRef(b []byte, ordinal int32, ok bool) []byte {
	if !ok || ordinal < 0 {
		return append(b, '~')
	}
	b = append(b, '@')
	return strconv.AppendInt(b, int64(ordinal), 10)
}

// dumpGenerated implements dump --api generated.
func dumpGenerated(a arguments) error {
	blobs, err := a.require("blobs")
	if err != nil {
		return err
	}
	schemas, err := stepSchemas(blobs, a.flags["filter"], a.positional)
	if err != nil {
		return err
	}
	prog, err := genProgram(schemas)
	if err != nil {
		return err
	}
	names := make([]string, 0, len(a.flags))
	for name := range a.flags {
		if name != "api" {
			names = append(names, name)
		}
	}
	sort.Strings(names)
	var args []string
	for _, name := range names {
		args = append(args, "--"+name, a.flags[name])
	}
	args = append(args, a.positional...)
	cmd := exec.Command(prog, args...)
	out, err := cmd.CombinedOutput()
	if err != nil {
		return fmt.Errorf("generated-API dump program: %w\n%s", err, out)
	}
	return nil
}

// stepSchemas applies the steps with the generic API and returns the data
// model they pass through: every type's schema in the states reached (as
// filtered), an object type's fields being the union over the states.
func stepSchemas(blobs, filter string, steps []string) ([]schema.Schema, error) {
	s, err := newSession(blobs, filter)
	if err != nil {
		return nil, err
	}
	byName := map[string]schema.Schema{}
	for _, step := range steps {
		if applyStep(s, step) != nil {
			break // the dump program reports the failure
		}
		for _, t := range s.engine.Types {
			prev, ok := byName[t.Schema.Name]
			switch {
			case !ok:
				byName[t.Schema.Name] = t.Schema
			case t.Schema.Kind == schema.ObjectKind && prev.Kind == schema.ObjectKind:
				if u, err := schema.UnionObject(prev, t.Schema); err == nil {
					byName[t.Schema.Name] = u
				}
			}
		}
	}
	out := make([]schema.Schema, 0, len(byName))
	for _, sc := range byName {
		out = append(out, sc)
	}
	sort.Slice(out, func(i, j int) bool { return out[i].Name < out[j].Name })
	return out, nil
}

const genCacheDirName = "hollow-parity-genapi"

var (
	genMu     sync.Mutex
	genBuilt  = map[string]string{}
	genSource struct {
		once sync.Once
		dir  string
		tag  string
		err  error
	}
)

// moduleSource locates this module's source (for the replace directive) and
// fingerprints it, so that a cached program is rebuilt when the library or
// the generator changes.
func moduleSource() (dir, tag string, err error) {
	genSource.once.Do(func() {
		dir := os.Getenv("HOLLOW_NATIVE_GO_DIR")
		if dir == "" {
			_, file, _, ok := runtime.Caller(0)
			if !ok {
				genSource.err = errors.New("cannot locate the hollow-native Go module source; set HOLLOW_NATIVE_GO_DIR")
				return
			}
			dir = filepath.Dir(filepath.Dir(filepath.Dir(file)))
		}
		mod, err := os.ReadFile(filepath.Join(dir, "go.mod"))
		if err != nil || !bytes.Contains(mod, []byte("module github.com/shadow-technologies/hollow-native/go\n")) {
			genSource.err = fmt.Errorf("hollow-native Go module source not found at %s; set HOLLOW_NATIVE_GO_DIR", dir)
			return
		}
		h := sha256.New()
		fmt.Fprintln(h, dir, runtime.Version())
		err = filepath.WalkDir(dir, func(path string, d fs.DirEntry, err error) error {
			if err != nil {
				return err
			}
			if d.IsDir() && (d.Name() == "testdata" || strings.HasPrefix(d.Name(), ".")) {
				return filepath.SkipDir
			}
			if d.IsDir() || !strings.HasSuffix(path, ".go") && d.Name() != "go.mod" || strings.HasSuffix(path, "_test.go") {
				return nil
			}
			info, err := d.Info()
			if err != nil {
				return err
			}
			fmt.Fprintln(h, path, info.Size(), info.ModTime().UnixNano())
			return nil
		})
		genSource.dir, genSource.tag, genSource.err = dir, hex.EncodeToString(h.Sum(nil)[:8]), err
	})
	return genSource.dir, genSource.tag, genSource.err
}

// genProgram returns the dump program of a data model, building it unless a
// current one is cached.
func genProgram(schemas []schema.Schema) (string, error) {
	dir, tag, err := moduleSource()
	if err != nil {
		return "", err
	}
	var model strings.Builder
	for _, s := range schemas {
		model.WriteString(schemaLine(s))
		model.WriteByte('\n')
	}
	sum := sha256.Sum256([]byte(tag + "\n" + model.String()))
	key := hex.EncodeToString(sum[:12])

	genMu.Lock()
	defer genMu.Unlock()
	if prog, ok := genBuilt[key]; ok {
		if _, err := os.Stat(prog); err == nil {
			return prog, nil
		}
	}
	root := filepath.Join(os.TempDir(), genCacheDirName)
	entry := filepath.Join(root, key)
	prog := filepath.Join(entry, "dump")
	if _, err := os.Stat(prog); err == nil {
		now := time.Now()
		os.Chtimes(entry, now, now)
		genBuilt[key] = prog
		return prog, nil
	}
	if err := os.MkdirAll(entry, 0o755); err != nil {
		return "", err
	}
	pruneGenCache(root, key)
	if err := buildProgram(dir, schemas, prog); err != nil {
		os.RemoveAll(entry)
		return "", err
	}
	genBuilt[key] = prog
	return prog, nil
}

// pruneGenCache deletes cached programs unused for a day.
func pruneGenCache(root, keep string) {
	entries, err := os.ReadDir(root)
	if err != nil {
		return
	}
	for _, e := range entries {
		info, err := e.Info()
		if err != nil || e.Name() == keep {
			continue
		}
		if time.Since(info.ModTime()) > 24*time.Hour {
			os.RemoveAll(filepath.Join(root, e.Name()))
		}
	}
}

// buildProgram generates the API and the dump program of schemas in a
// temporary module and builds it into prog.
func buildProgram(moduleDir string, schemas []schema.Schema, prog string) error {
	work, err := os.MkdirTemp(filepath.Dir(prog), "build-")
	if err != nil {
		return err
	}
	defer os.RemoveAll(work)
	cfg := codegen.Config{Package: "genapi", APIName: "ParityAPI"}
	apiSrc, err := codegen.Generate(schemas, cfg)
	if err != nil {
		return err
	}
	names, err := codegen.NamesOf(schemas, cfg)
	if err != nil {
		return err
	}
	mainSrc, err := dumpProgramSource(names)
	if err != nil {
		return err
	}
	if formatted, err := format.Source(mainSrc); err == nil {
		mainSrc = formatted
	} else {
		return fmt.Errorf("generated dump program does not parse (a driver bug): %w", err)
	}
	gomod := fmt.Sprintf("module hollowparitygen\n\ngo %s\n\nrequire github.com/shadow-technologies/hollow-native/go v0.0.0\n\nreplace github.com/shadow-technologies/hollow-native/go => %s\n", goVersion(moduleDir), moduleDir)
	files := map[string][]byte{
		"go.mod":           []byte(gomod),
		"main.go":          mainSrc,
		"genapi/genapi.go": apiSrc,
	}
	for name, data := range files {
		path := filepath.Join(work, name)
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			return err
		}
		if err := os.WriteFile(path, data, 0o644); err != nil {
			return err
		}
	}
	goTool, err := exec.LookPath("go")
	if err != nil {
		goTool = filepath.Join(runtime.GOROOT(), "bin", "go")
	}
	tmp := prog + ".tmp"
	// The temporary module has no VCS history of its own.
	cmd := exec.Command(goTool, "build", "-buildvcs=false", "-mod=mod", "-ldflags=-s -w", "-o", tmp, ".")
	cmd.Dir = work
	cmd.Env = append(os.Environ(), "GOWORK=off", "GOFLAGS=")
	if out, err := cmd.CombinedOutput(); err != nil {
		return fmt.Errorf("build generated-API dump program: %w\n%s", err, head(string(out), 30))
	}
	return os.Rename(tmp, prog)
}

func head(s string, lines int) string {
	parts := strings.SplitN(s, "\n", lines+1)
	if len(parts) > lines {
		parts = append(parts[:lines], "...")
	}
	return strings.Join(parts, "\n")
}

// dumpProgramSource writes the dump program of a generated API: for every
// type, a function rendering its records through the typed handles, and
// checking the typed lookups (list Get and Len, set Contains, map Get)
// against what iteration returned; a disagreement is marked with "!", which
// fails the comparison with the reference.
func dumpProgramSource(n codegen.Names) ([]byte, error) {
	known := map[string]bool{}
	for _, t := range n.Types {
		known[t.Schema.Name] = true
	}
	ord := func(typeName, expr string) string {
		if known[typeName] {
			return expr + ".Ordinal()"
		}
		return expr
	}
	var b strings.Builder
	p := func(format string, args ...any) { fmt.Fprintf(&b, format+"\n", args...) }
	p("// Code generated by the parity driver. DO NOT EDIT.\n")
	p("package main\n")
	p("import (")
	p("\t\"fmt\"\n\t\"os\"\n\t\"strconv\"\n")
	p("\t\"github.com/shadow-technologies/hollow-native/go/consumer\"")
	p("\t\"github.com/shadow-technologies/hollow-native/go/parity/godriver\"")
	p("\t\"github.com/shadow-technologies/hollow-native/go/read\"")
	p("\t\"hollowparitygen/genapi\"")
	p(")\n")
	p("var _ = strconv.AppendInt\n")
	p("func main() {")
	p("err := godriver.RunGeneratedDump(os.Args[1:], godriver.GeneratedAPI{")
	p("New: func(e read.Engine) godriver.RecordSource { return records(genapi.%s(e)) },", n.NewAPI)
	p("Bind: func(c *consumer.Consumer) func() godriver.RecordSource {")
	p("b := genapi.%s(c)", n.BindAPI)
	p("return func() godriver.RecordSource { return records(b.Current()) }")
	p("},")
	p("})")
	p("if err != nil {")
	p("fmt.Fprintln(os.Stderr, err)")
	p("os.Exit(1)")
	p("}")
	p("}\n")
	p("func records(a *genapi.%s) godriver.RecordSource {", n.API)
	p("return func(t read.TypeState, emit func(int32, []byte)) bool {")
	p("switch t.Schema.Name {")
	for i, t := range n.Types {
		p("case %q:", t.Schema.Name)
		p("dump%d(a, t, emit)", i)
	}
	p("default:")
	p("return false")
	p("}")
	p("return true")
	p("}")
	p("}\n")
	for i, t := range n.Types {
		s := t.Schema
		if s.Kind == schema.ObjectKind {
			quoted := make([]string, len(s.Fields))
			for j, f := range s.Fields {
				quoted[j] = strconv.Quote(f.Name)
			}
			p("var fields%d = []string{%s}\n", i, strings.Join(quoted, ", "))
		}
		p("func dump%d(a *genapi.%s, t read.TypeState, emit func(int32, []byte)) {", i, n.API)
		p("var b []byte")
		switch s.Kind {
		case schema.ObjectKind:
			p("order := godriver.FieldOrder(t.Schema, fields%d)", i)
			p("for r := range a.%s() {", t.All)
			p("b = b[:0]")
			p("for i, f := range order {")
			p("if i > 0 {")
			p("b = append(b, '\\t')")
			p("}")
			p("switch f {")
			for j, f := range s.Fields {
				p("case %d:", j)
				p("v, ok := r.%s()", t.Getters[j])
				switch f.Type {
				case schema.Reference:
					p("b = godriver.AppendRef(b, %s, ok)", ord(f.ReferencedType, "v"))
				case schema.Int:
					p("b = godriver.AppendInt(b, v, ok)")
				case schema.Long:
					p("b = godriver.AppendLong(b, v, ok)")
				case schema.Boolean:
					p("b = godriver.AppendBool(b, v, ok)")
				case schema.Float:
					p("b = godriver.AppendFloat(b, v, ok)")
				case schema.Double:
					p("b = godriver.AppendDouble(b, v, ok)")
				case schema.String:
					p("b = godriver.AppendString(b, v, ok)")
				case schema.Bytes:
					p("b = godriver.AppendBytes(b, v, ok)")
				}
			}
			p("default:")
			p("b = append(b, '?')")
			p("}")
			p("}")
			p("emit(r.Ordinal(), b)")
			p("}")
		case schema.ListKind:
			p("for l := range a.%s() {", t.All)
			p("b = append(b[:0], '[')")
			p("n := 0")
			p("for i, e := range l.All() {")
			p("if i > 0 {")
			p("b = append(b, ',')")
			p("}")
			p("b = strconv.AppendInt(b, int64(%s), 10)", ord(s.Element, "e"))
			p("if l.Get(i) != e {")
			p("b = append(b, '!')")
			p("}")
			p("n++")
			p("}")
			p("if n != l.Len() {")
			p("b = append(b, '!')")
			p("}")
			p("emit(l.Ordinal(), append(b, ']'))")
			p("}")
		case schema.SetKind:
			p("for s := range a.%s() {", t.All)
			p("b = append(b[:0], '{')")
			p("n := 0")
			p("for e := range s.All() {")
			p("if n > 0 {")
			p("b = append(b, ',')")
			p("}")
			p("b = strconv.AppendInt(b, int64(%s), 10)", ord(s.Element, "e"))
			p("if !s.Contains(e) {")
			p("b = append(b, '!')")
			p("}")
			p("n++")
			p("}")
			p("if n != s.Len() {")
			p("b = append(b, '!')")
			p("}")
			p("emit(s.Ordinal(), append(b, '}'))")
			p("}")
		case schema.MapKind:
			p("for m := range a.%s() {", t.All)
			p("b = append(b[:0], '{')")
			p("n := 0")
			p("for k, v := range m.All() {")
			p("if n > 0 {")
			p("b = append(b, ',')")
			p("}")
			p("b = strconv.AppendInt(b, int64(%s), 10)", ord(s.Key, "k"))
			p("b = append(b, ':')")
			p("b = strconv.AppendInt(b, int64(%s), 10)", ord(s.Value, "v"))
			p("if got, ok := m.Get(k); !ok || got != v {")
			p("b = append(b, '!')")
			p("}")
			p("n++")
			p("}")
			p("if n != m.Len() {")
			p("b = append(b, '!')")
			p("}")
			p("emit(m.Ordinal(), append(b, '}'))")
			p("}")
		}
		p("}\n")
	}
	return []byte(b.String()), nil
}

// goVersion returns the go directive of the module at dir, which a module
// requiring it must declare at least.
func goVersion(dir string) string {
	data, err := os.ReadFile(filepath.Join(dir, "go.mod"))
	if err == nil {
		for _, line := range strings.Split(string(data), "\n") {
			if v, ok := strings.CutPrefix(strings.TrimSpace(line), "go "); ok {
				return strings.TrimSpace(v)
			}
		}
	}
	return runtime.Version()[2:]
}
