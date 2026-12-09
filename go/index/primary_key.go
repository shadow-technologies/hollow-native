package index

import (
	"fmt"

	"github.com/shadow-technologies/hollow-native/go/read"
)

type PrimaryKey struct {
	fields []string
	unique *UniqueKey
}

func NewPrimaryKey(engine read.Engine, typeName string) (*PrimaryKey, error) {
	typ, ok := engine.Type(typeName)
	if !ok || typ.Object == nil {
		return nil, fmt.Errorf("object type %s not found", typeName)
	}
	if len(typ.Schema.PrimaryKey) == 0 {
		return nil, fmt.Errorf("type %s has no primary key", typeName)
	}
	fields := append([]string(nil), typ.Schema.PrimaryKey...)
	unique, err := NewUniqueKey(engine, typeName, fields...)
	if err != nil {
		return nil, err
	}
	return &PrimaryKey{fields: fields, unique: unique}, nil
}

func (p *PrimaryKey) Fields() []string {
	return append([]string(nil), p.fields...)
}

func (p *PrimaryKey) Find(values ...any) (int32, bool) {
	return p.unique.Find(values...)
}

func (p *PrimaryKey) Require(values ...any) (int32, error) {
	ordinal, ok := p.Find(values...)
	if !ok {
		return -1, fmt.Errorf("primary key %v not found", values)
	}
	return ordinal, nil
}

// TypeName returns the indexed object type name.
func (p *PrimaryKey) TypeName() string {
	if p.unique == nil {
		return ""
	}
	return p.unique.TypeName()
}

// ContainsDuplicates reports whether any key maps to multiple ordinals.
func (p *PrimaryKey) ContainsDuplicates() bool {
	if p.unique == nil {
		return false
	}
	return p.unique.ContainsDuplicates()
}

// DuplicateKeys returns keys mapped by multiple ordinals.
//
// If maxKeys is <= 0, all duplicate keys are returned.
func (p *PrimaryKey) DuplicateKeys(maxKeys int) []DuplicateKeyInfo {
	if p.unique == nil {
		return nil
	}
	return p.unique.DuplicateKeys(maxKeys)
}

// RecordKey returns resolved key field values for one ordinal.
func (p *PrimaryKey) RecordKey(ordinal int32) ([]any, bool) {
	if p.unique == nil {
		return nil, false
	}
	return p.unique.RecordKey(ordinal)
}

// ApproxHeapFootprintInBytes returns an approximate heap footprint.
func (p *PrimaryKey) ApproxHeapFootprintInBytes() int64 {
	if p.unique == nil {
		return 0
	}
	return p.unique.ApproxHeapFootprintInBytes()
}

// ListenForDeltaUpdates keeps the primary-key index current across consumer refreshes.
func (p *PrimaryKey) ListenForDeltaUpdates(c refreshTransitionRegistrar) error {
	if p.unique == nil {
		return fmt.Errorf("primary key index is not initialized")
	}
	return p.unique.ListenForDeltaUpdates(c)
}

// DetachFromDeltaUpdates stops automatic consumer refresh tracking.
func (p *PrimaryKey) DetachFromDeltaUpdates() {
	if p.unique != nil {
		p.unique.DetachFromDeltaUpdates()
	}
}

// LifecycleError returns the most recent lifecycle rebuild error.
func (p *PrimaryKey) LifecycleError() error {
	if p.unique == nil {
		return nil
	}
	return p.unique.LifecycleError()
}
