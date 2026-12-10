// SPDX-License-Identifier: Apache-2.0

package godriver

import (
	"context"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"os"
	"strconv"

	"github.com/shadow-technologies/hollow-native/go/consumer"
	"github.com/shadow-technologies/hollow-native/go/parity/scenario"
	"github.com/shadow-technologies/hollow-native/go/producer"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// produce --scenario FILE --out DIR [--from-cycle I] [--to-cycle J] [--restore-version V] [--incremental true]
func produce(a arguments) error {
	scenarioPath, err := a.require("scenario")
	if err != nil {
		return err
	}
	out, err := a.require("out")
	if err != nil {
		return err
	}
	scn, err := scenario.LoadScenario(scenarioPath)
	if err != nil {
		return err
	}
	from, err := a.int("from-cycle", 0)
	if err != nil {
		return err
	}
	to, err := a.int("to-cycle", int64(len(scn.Cycles)))
	if err != nil {
		return err
	}
	if from < 0 || to > int64(len(scn.Cycles)) || from > to {
		return fmt.Errorf("cycles [%d, %d) out of range for %d cycles", from, to, len(scn.Cycles))
	}
	// A producer has one data model: the one in effect at its first cycle.
	for i := from + 1; i < to; i++ {
		if scn.Cycles[i].Schema != "" {
			return fmt.Errorf("cycles %d..%d span a data model change at cycle %d; produce them separately", from, to, i)
		}
	}
	schemas, err := schema.ParseAll(scn.SchemaAt(int(from)))
	if err != nil {
		return fmt.Errorf("parse schema: %w", err)
	}
	opts, err := producerOptions(scn, out, from)
	if err != nil {
		return err
	}
	var restoreVersion *int64
	if v, ok := a.flags["restore-version"]; ok {
		version, err := strconv.ParseInt(v, 10, 64)
		if err != nil {
			return err
		}
		restoreVersion = &version
	}
	if a.flags["incremental"] == "true" {
		return produceIncremental(scn, schemas, opts, out, restoreVersion, int(from), int(to))
	}
	p, err := producer.New(opts.publisher, opts.options...)
	if err != nil {
		return err
	}
	if err := initializeDataModel(p.WriteEngine(), scn, schemas, p.InitializeDataModel); err != nil {
		return err
	}
	if restoreVersion != nil {
		// As Java's driver: producer.restore(version, blobRetriever).
		if err := p.Restore(context.Background(), *restoreVersion, consumer.FilesystemRetriever{Root: out}); err != nil {
			return fmt.Errorf("restore %d: %w", *restoreVersion, err)
		}
	}
	for i := from; i < to; i++ {
		cycle := scn.Cycles[i]
		if _, err := p.RunCycle(context.Background(), func(state *producer.WriteState) error {
			return populate(state.Engine(), schemas, cycle.Records)
		}); err != nil {
			return fmt.Errorf("cycle %d: %w", cycle.Version, err)
		}
	}
	return nil
}

type producerConfig struct {
	publisher producer.Publisher
	options   []producer.Option
}

// producerOptions configures a producer that publishes into out with
// Hollow's filesystem layout and mints the scenario's versions, starting at
// cycle first, as the Java driver's producer does.
func producerOptions(scn *scenario.Scenario, out string, first int64) (producerConfig, error) {
	publisher, err := producer.NewFilesystemPublisher(out)
	if err != nil {
		return producerConfig{}, err
	}
	cursor := int(first)
	opts := []producer.Option{
		producer.WithNumStatesBetweenSnapshots(0),
		producer.WithIntegrityCheck(os.Getenv("HOLLOW_NO_INTEGRITY") == ""),
		producer.WithVersionMinter(producer.VersionMinterFunc(func() int64 {
			v := scn.Cycles[cursor].Version
			cursor++
			return v
		})),
	}
	if scn.TargetMaxTypeShardSize > 0 {
		opts = append(opts, producer.WithTargetMaxTypeShardSize(scn.TargetMaxTypeShardSize))
	}
	if scn.TypeResharding {
		opts = append(opts, producer.WithTypeResharding(true))
	}
	return producerConfig{publisher: publisher, options: opts}, nil
}

// initializeDataModel pins the shard counts the scenario fixes and
// initializes the data model.
func initializeDataModel(engine *write.Engine, scn *scenario.Scenario, schemas []schema.Schema, initialize func(...schema.Schema) error) error {
	for _, s := range schemas {
		if n, ok := scn.NumShards[s.Name]; ok {
			if err := engine.AddTypeWithShards(s, int32(n)); err != nil {
				return err
			}
		}
	}
	return initialize(schemas...)
}

// registerTypes registers the data model, pinning the shard counts the
// scenario fixes.
func registerTypes(engine *write.Engine, scn *scenario.Scenario, schemas []schema.Schema) error {
	for _, s := range schemas {
		var err error
		if n, ok := scn.NumShards[s.Name]; ok {
			err = engine.AddTypeWithShards(s, int32(n))
		} else {
			err = engine.AddType(s)
		}
		if err != nil {
			return err
		}
	}
	return nil
}

// produceIncremental runs cycles [from, to) through the incremental
// producer: per cycle, the top-level records of the previous cycle that are
// gone are deleted by primary key, and the new and changed ones are added
// or modified as flat records.
func produceIncremental(scn *scenario.Scenario, schemas []schema.Schema, opts producerConfig, out string, restoreVersion *int64, from, to int) error {
	inc, err := producer.NewIncremental(opts.publisher, opts.options...)
	if err != nil {
		return err
	}
	if err := initializeDataModel(inc.WriteEngine(), scn, schemas, inc.InitializeDataModel); err != nil {
		return err
	}
	if restoreVersion != nil {
		if err := inc.Restore(context.Background(), *restoreVersion, consumer.FilesystemRetriever{Root: out}); err != nil {
			return fmt.Errorf("restore %d: %w", *restoreVersion, err)
		}
	}
	bySchema := map[string]schema.Schema{}
	for _, s := range schemas {
		bySchema[s.Name] = s
	}
	var previous []scenario.Record
	if from > 0 {
		previous = scn.Cycles[from-1].Records
	}
	for i := from; i < to; i++ {
		cycle := scn.Cycles[i]
		before, err := indexByKey(bySchema, previous)
		if err != nil {
			return err
		}
		after, err := indexByKey(bySchema, cycle.Records)
		if err != nil {
			return err
		}
		if _, err := inc.RunIncrementalCycle(context.Background(), func(state *producer.IncrementalWriteState) error {
			for _, k := range before.order {
				if _, ok := after.byKey[k]; !ok {
					was := before.byKey[k]
					if err := state.DeleteKey(write.RecordKey{Type: was.rec.Type, Key: was.key}); err != nil {
						return err
					}
				}
			}
			w := write.NewFlatRecordWriter(state.Engine())
			in := newIngester(w, schemas)
			for _, k := range after.order {
				now := after.byKey[k]
				if was, ok := before.byKey[k]; ok && was.canonical == now.canonical {
					continue
				}
				w.Reset()
				if _, err := in.add(now.rec.Type, now.rec.Data); err != nil {
					return fmt.Errorf("add %s: %w", now.rec.Type, err)
				}
				flat, err := w.Generate()
				if err != nil {
					return err
				}
				if err := state.AddOrModify(flat); err != nil {
					return err
				}
			}
			return nil
		}); err != nil {
			return fmt.Errorf("cycle %d: %w", cycle.Version, err)
		}
		previous = cycle.Records
	}
	return nil
}

// keyedRecord is a top-level record with its primary key resolved.
type keyedRecord struct {
	rec       scenario.Record
	key       []any
	canonical string
}

type keyedRecords struct {
	order []string
	byKey map[string]keyedRecord
}

// indexByKey indexes top-level records by type and primary key; a later
// record with the same key replaces an earlier one.
func indexByKey(schemas map[string]schema.Schema, records []scenario.Record) (keyedRecords, error) {
	out := keyedRecords{byKey: map[string]keyedRecord{}}
	for _, rec := range records {
		s, ok := schemas[rec.Type]
		if !ok || s.Kind != schema.ObjectKind || len(s.PrimaryKey) == 0 {
			return out, fmt.Errorf("incremental produce needs a primary key on top-level type %s", rec.Type)
		}
		data, _ := rec.Data.(map[string]any)
		key := make([]any, len(s.PrimaryKey))
		raw := make([]any, len(s.PrimaryKey))
		for i, path := range s.PrimaryKey {
			var field *schema.Field
			for j := range s.Fields {
				if s.Fields[j].Name == path {
					field = &s.Fields[j]
				}
			}
			if field == nil || field.Type == schema.Reference {
				return out, fmt.Errorf("incremental produce needs top-level scalar primary key fields; %s has %s", rec.Type, path)
			}
			if v, ok := data[path]; ok && v != nil {
				value, err := scalarValue(field.Type, v)
				if err != nil {
					return out, fmt.Errorf("%s.%s: %w", rec.Type, path, err)
				}
				key[i], raw[i] = value, v
			}
		}
		id, err := json.Marshal(raw)
		if err != nil {
			return out, err
		}
		canonical, err := json.Marshal(withoutNulls(rec.Data))
		if err != nil {
			return out, err
		}
		k := rec.Type + "|" + string(id)
		if _, ok := out.byKey[k]; !ok {
			out.order = append(out.order, k)
		}
		out.byKey[k] = keyedRecord{rec: rec, key: key, canonical: string(canonical)}
	}
	return out, nil
}

// withoutNulls drops null object members, recursively; encoding/json then
// writes object keys sorted, which makes the encoding canonical.
func withoutNulls(v any) any {
	switch x := v.(type) {
	case map[string]any:
		out := make(map[string]any, len(x))
		for k, e := range x {
			if e != nil {
				out[k] = withoutNulls(e)
			}
		}
		return out
	case []any:
		out := make([]any, len(x))
		for i, e := range x {
			out[i] = withoutNulls(e)
		}
		return out
	}
	return v
}

// populate adds every record of a cycle.
func populate(engine *write.Engine, schemas []schema.Schema, records []scenario.Record) error {
	in := newIngester(engine, schemas)
	for _, rec := range records {
		if _, err := in.add(rec.Type, rec.Data); err != nil {
			return fmt.Errorf("add %s: %w", rec.Type, err)
		}
	}
	return nil
}

// recordSink is what the ingester adds records to: a write engine or a
// flat record writer.
type recordSink interface {
	NewObjectRecord(typeName string) (*write.ObjectRecord, error)
	AddObject(*write.ObjectRecord) (int32, error)
	AddList(typeName string, elements []write.Ref) (int32, error)
	AddSet(typeName string, elements []write.Ref) (int32, error)
	AddMap(typeName string, entries []write.MapEntry) (int32, error)
}

// ingester adds schema-typed JSON values to a write engine or flat record,
// children first, with reusable write records (as Java's driver uses
// HollowObjectWriteRecord).
type ingester struct {
	engine  recordSink
	schemas map[string]schema.Schema
	free    map[string][]*write.ObjectRecord
	refs    [][]write.Ref
	entries [][]write.MapEntry
}

func newIngester(engine recordSink, schemas []schema.Schema) *ingester {
	in := &ingester{engine: engine, schemas: map[string]schema.Schema{}, free: map[string][]*write.ObjectRecord{}}
	for _, s := range schemas {
		in.schemas[s.Name] = s
	}
	return in
}

// record takes a reusable record of an object type (records nest, so each
// level of a nested value needs its own).
func (in *ingester) record(typ string) (*write.ObjectRecord, error) {
	if free := in.free[typ]; len(free) > 0 {
		rec := free[len(free)-1]
		in.free[typ] = free[:len(free)-1]
		rec.Reset()
		return rec, nil
	}
	return in.engine.NewObjectRecord(typ)
}

func (in *ingester) add(typ string, value any) (write.Ref, error) {
	s, ok := in.schemas[typ]
	if !ok {
		return -1, fmt.Errorf("unknown type %s", typ)
	}
	switch s.Kind {
	case schema.ObjectKind:
		fields, ok := value.(map[string]any)
		if !ok {
			return -1, fmt.Errorf("%s: expected JSON object", typ)
		}
		rec, err := in.record(typ)
		if err != nil {
			return -1, err
		}
		defer func() { in.free[typ] = append(in.free[typ], rec) }()
		for _, field := range s.Fields {
			v, ok := fields[field.Name]
			if !ok || v == nil {
				continue
			}
			if err := in.setField(rec, field, v); err != nil {
				return -1, fmt.Errorf("%s.%s: %w", typ, field.Name, err)
			}
		}
		ordinal, err := in.engine.AddObject(rec)
		return write.Ref(ordinal), err
	case schema.ListKind, schema.SetKind:
		elements, ok := value.([]any)
		if !ok {
			return -1, fmt.Errorf("%s: expected JSON array", typ)
		}
		refs := in.takeRefs()
		defer func() { in.refs = append(in.refs, refs) }()
		for _, element := range elements {
			ref, err := in.add(s.Element, element)
			if err != nil {
				return -1, err
			}
			refs = append(refs, ref)
		}
		var ordinal int32
		var err error
		if s.Kind == schema.ListKind {
			ordinal, err = in.engine.AddList(typ, refs)
		} else {
			ordinal, err = in.engine.AddSet(typ, refs)
		}
		return write.Ref(ordinal), err
	case schema.MapKind:
		pairs, ok := value.([]any)
		if !ok {
			return -1, fmt.Errorf("%s: expected JSON array of pairs", typ)
		}
		entries := in.takeEntries()
		defer func() { in.entries = append(in.entries, entries) }()
		for _, pair := range pairs {
			kv, ok := pair.([]any)
			if !ok || len(kv) != 2 {
				return -1, fmt.Errorf("%s: expected [key, value] pair", typ)
			}
			key, err := in.add(s.Key, kv[0])
			if err != nil {
				return -1, err
			}
			val, err := in.add(s.Value, kv[1])
			if err != nil {
				return -1, err
			}
			entries = append(entries, write.MapEntry{Key: key, Value: val})
		}
		ordinal, err := in.engine.AddMap(typ, entries)
		return write.Ref(ordinal), err
	}
	return -1, fmt.Errorf("unsupported schema kind for %s", typ)
}

func (in *ingester) takeRefs() []write.Ref {
	if n := len(in.refs); n > 0 {
		refs := in.refs[n-1][:0]
		in.refs = in.refs[:n-1]
		return refs
	}
	return nil
}

func (in *ingester) takeEntries() []write.MapEntry {
	if n := len(in.entries); n > 0 {
		entries := in.entries[n-1][:0]
		in.entries = in.entries[:n-1]
		return entries
	}
	return nil
}

// setField sets one field of an object record from its scenario JSON value.
func (in *ingester) setField(rec *write.ObjectRecord, field schema.Field, v any) error {
	if field.Type == schema.Reference {
		ref, err := in.add(field.ReferencedType, v)
		if err != nil {
			return err
		}
		rec.SetReference(field.Name, int32(ref))
		return nil
	}
	value, err := scalarValue(field.Type, v)
	if err != nil {
		return err
	}
	switch x := value.(type) {
	case int32:
		rec.SetInt(field.Name, x)
	case int64:
		rec.SetLong(field.Name, x)
	case float32:
		rec.SetFloat(field.Name, x)
	case float64:
		rec.SetDouble(field.Name, x)
	case bool:
		rec.SetBoolean(field.Name, x)
	case string:
		rec.SetString(field.Name, x)
	case []byte:
		rec.SetBytes(field.Name, x)
	}
	return nil
}

// scalarValue converts a scenario JSON value to the Go type the library's
// write and index APIs take for a field type.
func scalarValue(typ schema.FieldType, v any) (any, error) {
	switch typ {
	case schema.Int:
		n, err := strconv.ParseInt(string(v.(json.Number)), 10, 32)
		return int32(n), err
	case schema.Long:
		return strconv.ParseInt(string(v.(json.Number)), 10, 64)
	case schema.Reference:
		n, err := strconv.ParseInt(string(v.(json.Number)), 10, 32)
		return int32(n), err
	case schema.Float:
		n, err := strconv.ParseFloat(fmt.Sprint(v), 32)
		return float32(n), err
	case schema.Double:
		return strconv.ParseFloat(fmt.Sprint(v), 64)
	case schema.Boolean:
		b, ok := v.(bool)
		if !ok {
			return nil, fmt.Errorf("expected boolean")
		}
		return b, nil
	case schema.String:
		s, ok := v.(string)
		if !ok {
			return nil, fmt.Errorf("expected string")
		}
		return s, nil
	case schema.Bytes:
		s, ok := v.(string)
		if !ok {
			return nil, fmt.Errorf("expected hex string")
		}
		return hex.DecodeString(s)
	}
	return nil, fmt.Errorf("unsupported field type %s", typ)
}
