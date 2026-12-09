package producer

import (
	"context"
	"fmt"
	"reflect"
	"sort"
	"strings"

	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

type Incremental struct {
	producer     *Producer
	objectSchema schema.Schema
	keyFields    []string
	records      map[string]write.Record
	dirty        bool
}

func NewIncremental(producer *Producer, objectSchema schema.Schema, keyField string) (*Incremental, error) {
	if producer == nil {
		return nil, fmt.Errorf("producer is required")
	}
	if objectSchema.Kind != schema.ObjectKind {
		return nil, fmt.Errorf("incremental producer requires an object schema")
	}
	if keyField == "" {
		return nil, fmt.Errorf("primary key field is required")
	}
	if !objectSchemaHasField(objectSchema, keyField) {
		return nil, fmt.Errorf("primary key field %s not found in schema %s", keyField, objectSchema.Name)
	}
	return &Incremental{producer: producer, objectSchema: objectSchema, keyFields: []string{keyField}, records: map[string]write.Record{}}, nil
}

func NewIncrementalWithPrimaryKey(producer *Producer, objectSchema schema.Schema) (*Incremental, error) {
	if len(objectSchema.PrimaryKey) == 0 {
		return nil, fmt.Errorf("object schema %s has no primary key", objectSchema.Name)
	}
	for _, keyField := range objectSchema.PrimaryKey {
		if !objectSchemaHasField(objectSchema, keyField) {
			return nil, fmt.Errorf("primary key field %s not found in schema %s", keyField, objectSchema.Name)
		}
	}
	return &Incremental{
		producer:     producer,
		objectSchema: objectSchema,
		keyFields:    append([]string(nil), objectSchema.PrimaryKey...),
		records:      map[string]write.Record{},
	}, nil
}

func (p *Incremental) AddOrModify(record write.Record) error {
	key, err := p.keyForRecord(record)
	if err != nil {
		return err
	}
	if existing, ok := p.records[key]; ok && recordsEqual(existing, record) {
		return nil
	}
	p.records[key] = record
	p.dirty = true
	return nil
}

func (p *Incremental) AddIfAbsent(record write.Record) (bool, error) {
	key, err := p.keyForRecord(record)
	if err != nil {
		return false, err
	}
	if _, ok := p.records[key]; ok {
		return false, nil
	}
	p.records[key] = record
	p.dirty = true
	return true, nil
}

func (p *Incremental) Modify(record write.Record) error {
	key, err := p.keyForRecord(record)
	if err != nil {
		return err
	}
	if _, ok := p.records[key]; !ok {
		return fmt.Errorf("record with primary key %v does not exist", p.primaryKeyValues(record))
	}
	if recordsEqual(p.records[key], record) {
		return nil
	}
	p.records[key] = record
	p.dirty = true
	return nil
}

func (p *Incremental) Delete(key any) {
	_ = p.DeleteByKey(key)
}

func (p *Incremental) DeleteByKey(values ...any) error {
	key, err := p.keyForValues(values...)
	if err != nil {
		return err
	}
	if _, ok := p.records[key]; ok {
		delete(p.records, key)
		p.dirty = true
	}
	return nil
}

func (p *Incremental) DeleteRecord(record write.Record) error {
	key, err := p.keyForRecord(record)
	if err != nil {
		return err
	}
	if _, ok := p.records[key]; ok {
		delete(p.records, key)
		p.dirty = true
	}
	return nil
}

func (p *Incremental) RunCycle(ctx context.Context, version int64) error {
	if !p.dirty {
		return nil
	}
	keys := make([]string, 0, len(p.records))
	for key := range p.records {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	if err := p.producer.RunSnapshotCycle(ctx, version, func(engine *write.Engine) error {
		if err := engine.AddType(p.objectSchema); err != nil {
			return err
		}
		for _, key := range keys {
			if _, err := engine.Add(p.objectSchema.Name, p.records[key]); err != nil {
				return err
			}
		}
		return nil
	}); err != nil {
		return err
	}
	p.dirty = false
	return nil
}

func (p *Incremental) keyForRecord(record write.Record) (string, error) {
	values := make([]any, len(p.keyFields))
	for idx, field := range p.keyFields {
		value, ok := record[field]
		if !ok {
			return "", fmt.Errorf("record missing primary key field %s", field)
		}
		values[idx] = value
	}
	return p.keyForValues(values...)
}

func (p *Incremental) keyForValues(values ...any) (string, error) {
	if len(values) != len(p.keyFields) {
		return "", fmt.Errorf("expected %d primary key values, got %d", len(p.keyFields), len(values))
	}
	parts := make([]string, len(values))
	for idx, value := range values {
		parts[idx] = fmt.Sprint(value)
	}
	return strings.Join(parts, "\x00"), nil
}

func objectSchemaHasField(objectSchema schema.Schema, fieldName string) bool {
	for _, field := range objectSchema.Fields {
		if field.Name == fieldName {
			return true
		}
	}
	return false
}

func (p *Incremental) primaryKeyValues(record write.Record) []any {
	values := make([]any, len(p.keyFields))
	for idx, field := range p.keyFields {
		values[idx] = record[field]
	}
	return values
}

func recordsEqual(a, b write.Record) bool {
	return reflect.DeepEqual(a, b)
}
