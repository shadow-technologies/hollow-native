// SPDX-License-Identifier: Apache-2.0

package godriver

import (
	"bufio"
	"fmt"
	"math"
	"math/bits"
	"os"
	"path/filepath"
	"runtime"
	"sort"
	"strconv"
	"strings"
	"unicode/utf16"

	"github.com/shadow-technologies/hollow-native/go/checksum"
	"github.com/shadow-technologies/hollow-native/go/consumer"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// dump --blobs DIR --out DIR [--filter FILE] [--mode ordinal|logical|both] [--api generated] STEP...
func dump(a arguments) error {
	if api := a.flags["api"]; api != "" {
		if api != "generated" {
			return fmt.Errorf("unknown --api %q", api)
		}
		return dumpGenerated(a)
	}
	return dumpWith(a, nil)
}

// dumpWith runs the dump command. With api set, ordinal dumps read every
// record through it instead of the generic API.
func dumpWith(a arguments, api *GeneratedAPI) error {
	blobs, err := a.require("blobs")
	if err != nil {
		return err
	}
	out, err := a.require("out")
	if err != nil {
		return err
	}
	if err := os.MkdirAll(out, 0o755); err != nil {
		return err
	}
	mode := a.flags["mode"]
	s, err := newSession(blobs, a.flags["filter"])
	if err != nil {
		return err
	}
	var current func() RecordSource
	if api != nil {
		s.onConsumer = func(c *consumer.Consumer) { current = api.Bind(c) }
	}
	for i, step := range a.positional {
		if err := applyStep(s, step); err != nil {
			return os.WriteFile(filepath.Join(out, fmt.Sprintf("step-%d.error", i)), []byte(err.Error()), 0o644)
		}
		d := newDumper(s.engine)
		if api != nil {
			// Reader steps read through an API created over the state; refresh
			// steps through the API bound to the consumer, as an application
			// following a consumer would.
			if s.lastWasRefresh {
				d.records = current()
			} else {
				d.records = api.New(s.engine)
			}
		}
		if mode != "logical" {
			if err := d.writeFile(filepath.Join(out, fmt.Sprintf("step-%d.ordinal.dump", i)), func(w *bufio.Writer) { d.ordinal(w, s.consumerV, s.transitions) }); err != nil {
				return err
			}
			if err := d.writeFile(filepath.Join(out, fmt.Sprintf("step-%d.checksum.dump", i)), d.checksum); err != nil {
				return err
			}
		}
		if mode != "ordinal" {
			if err := d.writeFile(filepath.Join(out, fmt.Sprintf("step-%d.logical.dump", i)), d.logical); err != nil {
				return err
			}
		}
	}
	return nil
}

// applyStep applies one step, turning a library panic into a step failure.
func applyStep(s *session, step string) (err error) {
	defer func() {
		if r := recover(); r != nil {
			err = fmt.Errorf("panic: %v\n%s", r, panicSite())
		}
	}()
	return s.apply(step)
}

// dumper renders the canonical parity dumps of a read state. The format is
// specified in parity/README.md and must stay byte-identical across drivers.
type dumper struct {
	engine read.Engine
	types  []read.TypeState
	byName map[string]read.TypeState
	memo   map[string][]string
	// records, when set, renders the ordinal dump's records instead of the
	// generic API (the generated-API dump).
	records RecordSource
}

func newDumper(engine read.Engine) *dumper {
	d := &dumper{engine: engine, byName: map[string]read.TypeState{}, memo: map[string][]string{}}
	d.types = append(d.types, engine.Types...)
	sort.Slice(d.types, func(i, j int) bool { return d.types[i].Schema.Name < d.types[j].Schema.Name })
	for _, t := range d.types {
		d.byName[t.Schema.Name] = t
	}
	return d
}

func (d *dumper) writeFile(path string, write func(*bufio.Writer)) (err error) {
	defer func() {
		if r := recover(); r != nil {
			err = fmt.Errorf("panic while reading the state: %v\n%s", r, panicSite())
		}
	}()
	f, err := os.Create(path)
	if err != nil {
		return err
	}
	w := bufio.NewWriterSize(f, 1<<16)
	write(w)
	if err := w.Flush(); err != nil {
		f.Close()
		return err
	}
	return f.Close()
}

// forEachOrdinal calls fn for every populated ordinal in ascending order and
// returns the count and the highest populated ordinal (-1 when empty).
func forEachOrdinal(words []uint64, fn func(ordinal int32)) (count int, maxOrdinal int32) {
	maxOrdinal = -1
	for w, word := range words {
		for word != 0 {
			bit := bits.TrailingZeros64(word)
			ordinal := int32(w*64 + bit)
			if fn != nil {
				fn(ordinal)
			}
			count++
			maxOrdinal = ordinal
			word &^= 1 << uint(bit)
		}
	}
	return count, maxOrdinal
}

func schemaLine(s schema.Schema) string {
	var b strings.Builder
	switch s.Kind {
	case schema.ObjectKind:
		b.WriteString("OBJECT " + s.Name)
		if len(s.PrimaryKey) > 0 {
			b.WriteString(" pk(" + strings.Join(s.PrimaryKey, ",") + ")")
		}
		b.WriteString(" {")
		for i, f := range s.Fields {
			if i > 0 {
				b.WriteByte(',')
			}
			b.WriteString(f.Name + ":" + string(f.Type))
			if f.Type == schema.Reference {
				b.WriteString("(" + f.ReferencedType + ")")
			}
		}
		b.WriteByte('}')
	case schema.ListKind:
		b.WriteString("LIST " + s.Name + "<" + s.Element + ">")
	case schema.SetKind:
		b.WriteString("SET " + s.Name + "<" + s.Element + ">")
		if len(s.HashKey) > 0 {
			b.WriteString(" hk(" + strings.Join(s.HashKey, ",") + ")")
		}
	case schema.MapKind:
		b.WriteString("MAP " + s.Name + "<" + s.Key + "," + s.Value + ">")
		if len(s.HashKey) > 0 {
			b.WriteString(" hk(" + strings.Join(s.HashKey, ",") + ")")
		}
	}
	return b.String()
}

func (d *dumper) ordinal(w *bufio.Writer, consumerVersion int64, transitions []string) {
	w.WriteString("#hollow-parity-dump v1 ordinal\n")
	if consumerVersion != noConsumerVersion {
		fmt.Fprintf(w, "version %d\n", consumerVersion)
		fmt.Fprintf(w, "transitions %s\n", strings.Join(transitions, ","))
	}
	tags := make([]string, 0, len(d.engine.Header.HeaderTags))
	for k := range d.engine.Header.HeaderTags {
		tags = append(tags, k)
	}
	sort.Strings(tags)
	for _, k := range tags {
		fmt.Fprintf(w, "tag %s %s\n", quote(k), quote(d.engine.Header.HeaderTags[k]))
	}
	var b []byte
	for _, t := range d.types {
		words := t.PopulatedOrdinals()
		count, maxOrdinal := forEachOrdinal(words, nil)
		fmt.Fprintf(w, "type %s %s count=%d max=%d shards=%d\n", t.Schema.Name, strings.ToUpper(t.Schema.Kind.String()), count, maxOrdinal, t.NumShards)
		fmt.Fprintf(w, "schema %s\n", schemaLine(t.Schema))
		if d.records != nil {
			emit := func(ordinal int32, record []byte) {
				b = strconv.AppendInt(b[:0], int64(ordinal), 10)
				b = append(b, '\t')
				b = append(b, record...)
				b = append(b, '\n')
				w.Write(b)
			}
			if !d.records(t, emit) {
				fmt.Fprintf(w, "!type %s is not in the generated API\n", t.Schema.Name)
			}
			continue
		}
		forEachOrdinal(words, func(ordinal int32) {
			b = strconv.AppendInt(b[:0], int64(ordinal), 10)
			b = append(b, '\t')
			b = d.ordinalRecord(b, t, ordinal)
			b = append(b, '\n')
			w.Write(b)
		})
	}
}

// checksum writes the state's checksum, kept apart from the record dump so
// that each is judged on its own. A library panic is reported in the dump.
func (d *dumper) checksum(w *bufio.Writer) {
	w.WriteString("#hollow-parity-dump v1 checksum\n")
	func() {
		defer func() {
			if r := recover(); r != nil {
				fmt.Fprintf(w, "checksum unavailable: panic: %v\n%s\n", r, panicSite())
			}
		}()
		fmt.Fprintf(w, "checksum %d\n", checksum.ForEngine(d.engine))
	}()
}

func (d *dumper) ordinalRecord(b []byte, t read.TypeState, ordinal int32) []byte {
	switch {
	case t.Object != nil:
		for i, f := range t.Schema.Fields {
			if i > 0 {
				b = append(b, '\t')
			}
			if f.Type == schema.Reference {
				if ref, ok := t.Object.ReadOrdinalByIndex(ordinal, i); ok && ref >= 0 {
					b = append(b, '@')
					b = strconv.AppendInt(b, int64(ref), 10)
				} else {
					b = append(b, '~')
				}
			} else {
				b = appendScalar(b, t.Object, ordinal, i, f.Type)
			}
		}
	case t.List != nil:
		b = append(b, '[')
		for i, e := range t.List.Elements(ordinal) {
			if i > 0 {
				b = append(b, ',')
			}
			b = strconv.AppendInt(b, int64(e), 10)
		}
		b = append(b, ']')
	case t.Set != nil:
		b = append(b, '{')
		for i, e := range t.Set.Elements(ordinal) {
			if i > 0 {
				b = append(b, ',')
			}
			b = strconv.AppendInt(b, int64(e), 10)
		}
		b = append(b, '}')
	case t.Map != nil:
		b = append(b, '{')
		for i, e := range t.Map.Entries(ordinal) {
			if i > 0 {
				b = append(b, ',')
			}
			b = strconv.AppendInt(b, int64(e.KeyOrdinal), 10)
			b = append(b, ':')
			b = strconv.AppendInt(b, int64(e.ValueOrdinal), 10)
		}
		b = append(b, '}')
	}
	return b
}

// appendScalar appends a non-reference field in canonical form (~ for null).
func appendScalar(b []byte, o *read.ObjectState, ordinal int32, field int, typ schema.FieldType) []byte {
	switch typ {
	case schema.Int:
		if v, ok := o.ReadIntByIndex(ordinal, field); ok {
			return strconv.AppendInt(b, int64(v), 10)
		}
	case schema.Long:
		if v, ok := o.ReadLongByIndex(ordinal, field); ok {
			return strconv.AppendInt(b, v, 10)
		}
	case schema.Boolean:
		if v, ok := o.ReadBoolByIndex(ordinal, field); ok {
			return strconv.AppendBool(b, v)
		}
	case schema.Float:
		if v, ok := o.ReadFloatByIndex(ordinal, field); ok {
			return appendHex(append(b, 'f'), uint64(math.Float32bits(v)), 8)
		}
	case schema.Double:
		if v, ok := o.ReadDoubleByIndex(ordinal, field); ok {
			return appendHex(append(b, 'd'), math.Float64bits(v), 16)
		}
	case schema.String:
		if v, ok := o.ReadStringByIndex(ordinal, field); ok {
			return appendQuoted(b, v)
		}
	case schema.Bytes:
		if v, ok := o.ReadBytesByIndex(ordinal, field); ok {
			b = append(b, 'x')
			for _, c := range v {
				b = appendHex(b, uint64(c), 2)
			}
			return b
		}
	}
	return append(b, '~')
}

func appendHex(b []byte, v uint64, digits int) []byte {
	const hexDigits = "0123456789abcdef"
	for shift := (digits - 1) * 4; shift >= 0; shift -= 4 {
		b = append(b, hexDigits[(v>>uint(shift))&0xf])
	}
	return b
}

// appendQuoted writes s as a quoted, pure-ASCII string: everything outside
// printable ASCII becomes \uXXXX UTF-16 code unit escapes.
func appendQuoted(b []byte, s string) []byte {
	b = append(b, '"')
	for _, r := range s {
		switch {
		case r == '"' || r == '\\':
			b = append(b, '\\', byte(r))
		case r >= 0x20 && r < 0x7f:
			b = append(b, byte(r))
		case r >= 0x10000:
			hi, lo := utf16.EncodeRune(r)
			b = appendHex(append(b, '\\', 'u'), uint64(hi), 4)
			b = appendHex(append(b, '\\', 'u'), uint64(lo), 4)
		default:
			b = appendHex(append(b, '\\', 'u'), uint64(r), 4)
		}
	}
	return append(b, '"')
}

func quote(s string) string { return string(appendQuoted(nil, s)) }

func (d *dumper) logical(w *bufio.Writer) {
	w.WriteString("#hollow-parity-dump v1 logical\n")
	for _, t := range d.types {
		var rendered []string
		forEachOrdinal(t.PopulatedOrdinals(), func(ordinal int32) {
			rendered = append(rendered, d.render(t, ordinal))
		})
		sort.Strings(rendered)
		fmt.Fprintf(w, "type %s %s count=%d\n", t.Schema.Name, strings.ToUpper(t.Schema.Kind.String()), len(rendered))
		fmt.Fprintf(w, "schema %s\n", schemaLine(t.Schema))
		for _, r := range rendered {
			w.WriteString(r)
			w.WriteByte('\n')
		}
	}
}

// render renders a record with every reference inlined, so the text is
// independent of ordinal assignment.
func (d *dumper) render(t read.TypeState, ordinal int32) string {
	memo := d.memo[t.Schema.Name]
	if int(ordinal) < len(memo) && memo[ordinal] != "" {
		return memo[ordinal]
	}
	var b []byte
	switch {
	case t.Object != nil:
		b = append(b, '(')
		for i, f := range t.Schema.Fields {
			if i > 0 {
				b = append(b, ',')
			}
			if f.Type == schema.Reference {
				if ref, ok := t.Object.ReadOrdinalByIndex(ordinal, i); ok && ref >= 0 {
					b = append(b, d.renderRef(f.ReferencedType, ref)...)
				} else {
					b = append(b, '~')
				}
			} else {
				b = appendScalar(b, t.Object, ordinal, i, f.Type)
			}
		}
		b = append(b, ')')
	case t.List != nil:
		b = append(b, '[')
		for i, e := range t.List.Elements(ordinal) {
			if i > 0 {
				b = append(b, ',')
			}
			b = append(b, d.renderRef(t.Schema.Element, e)...)
		}
		b = append(b, ']')
	case t.Set != nil:
		var parts []string
		for _, e := range t.Set.Elements(ordinal) {
			parts = append(parts, d.renderRef(t.Schema.Element, e))
		}
		sort.Strings(parts)
		b = append(b, '{')
		b = append(b, strings.Join(parts, ",")...)
		b = append(b, '}')
	case t.Map != nil:
		var parts []string
		for _, e := range t.Map.Entries(ordinal) {
			parts = append(parts, d.renderRef(t.Schema.Key, e.KeyOrdinal)+"="+d.renderRef(t.Schema.Value, e.ValueOrdinal))
		}
		sort.Strings(parts)
		b = append(b, '{')
		b = append(b, strings.Join(parts, ",")...)
		b = append(b, '}')
	}
	out := string(b)
	if int(ordinal) >= len(memo) {
		grown := make([]string, int(ordinal)+1+len(memo)/2)
		copy(grown, memo)
		memo = grown
		d.memo[t.Schema.Name] = memo
	}
	memo[ordinal] = out
	return out
}

func (d *dumper) renderRef(typ string, ordinal int32) string {
	t, ok := d.byName[typ]
	if !ok {
		return "?" + typ // referenced type was filtered out of this state
	}
	return d.render(t, ordinal)
}

// panicSite names the library frames a recovered panic came through, so a
// crash is attributable without rerunning under a debugger.
func panicSite() string {
	pcs := make([]uintptr, 32)
	frames := runtime.CallersFrames(pcs[:runtime.Callers(2, pcs)])
	var lines []string
	for {
		frame, more := frames.Next()
		if strings.Contains(frame.Function, "hollow-native/go/") && !strings.Contains(frame.Function, "/parity/") {
			lines = append(lines, fmt.Sprintf("  at %s (%s:%d)", frame.Function[strings.LastIndex(frame.Function, "/")+1:], filepath.Base(frame.File), frame.Line))
		}
		if !more || len(lines) == 4 {
			break
		}
	}
	return strings.Join(lines, "\n")
}

func float32bits(v float32) uint32 { return math.Float32bits(v) }
func float64bits(v float64) uint64 { return math.Float64bits(v) }
