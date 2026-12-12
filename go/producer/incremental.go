// SPDX-License-Identifier: Apache-2.0

package producer

import (
	"context"
	"errors"
	"fmt"
	"sync/atomic"
	"time"

	"github.com/shadow-technologies/hollow-native/go/consumer"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// Incremental is a producer fed with changes rather than complete states
// (Java's HollowProducer.Incremental). Each cycle carries every record of
// the previous state over; the records the cycle's changes name, by type
// and primary key, are removed together with everything they reference
// that no other record references, and the added and modified records are
// added with everything they reference.
//
// The types changed must be object types with a primary key. An
// Incremental is safe to call from several goroutines; cycles take turns.
type Incremental struct {
	p *Producer
}

// NewIncremental returns an incremental producer publishing through
// publisher. It takes the same options as New.
func NewIncremental(publisher Publisher, opts ...Option) (*Incremental, error) {
	p, err := New(publisher, opts...)
	if err != nil {
		return nil, err
	}
	return &Incremental{p: p}, nil
}

// WriteEngine returns the producer's write engine.
func (inc *Incremental) WriteEngine() *write.Engine { return inc.p.WriteEngine() }

// InitializeDataModel registers the types of the data model.
func (inc *Incremental) InitializeDataModel(schemas ...schema.Schema) error {
	return inc.p.InitializeDataModel(schemas...)
}

// InitializeDataModelFromStructs registers the types the given structs map
// to.
func (inc *Incremental) InitializeDataModelFromStructs(prototypes ...any) error {
	return inc.p.InitializeDataModelFromStructs(prototypes...)
}

// Restore continues the delta chain of a published version, loaded from a
// blob store; see Producer.Restore.
func (inc *Incremental) Restore(ctx context.Context, version int64, retriever consumer.BlobRetriever) error {
	return inc.p.Restore(ctx, version, retriever)
}

// RestoreState continues the delta chain of a published state the caller
// loaded; see Producer.RestoreState.
func (inc *Incremental) RestoreState(version int64, state *read.Engine) error {
	return inc.p.RestoreState(version, state)
}

// AddListener adds a listener; see Producer.AddListener.
func (inc *Incremental) AddListener(listener any) error { return inc.p.AddListener(listener) }

// RemoveListener removes a listener added before; see
// [Producer.RemoveListener].
func (inc *Incremental) RemoveListener(listener any) { inc.p.RemoveListener(listener) }

// ReadState returns the state of the last announced (or restored) version.
func (inc *Incremental) ReadState() *ReadState { return inc.p.ReadState() }

// LastVersion returns the version of the last successful cycle that
// published, or the restored version, or VersionNone.
func (inc *Incremental) LastVersion() int64 { return inc.p.LastVersion() }

// Metrics returns the producer's metrics.
func (inc *Incremental) Metrics() Metrics { return inc.p.Metrics() }

// RunIncrementalCycle runs a cycle whose changes populate makes
// (runIncrementalCycle). A cycle without changes, or whose changes leave
// the state as it was, publishes nothing. It returns the version of the
// last successful cycle that published.
func (inc *Incremental) RunIncrementalCycle(ctx context.Context, populate func(*IncrementalWriteState) error) (int64, error) {
	if populate == nil {
		return VersionNone, errors.New("producer: populate callback is required")
	}
	p := inc.p
	p.mu.Lock()
	defer p.mu.Unlock()
	return p.runCycle(ctx, func(ls listeners, s *WriteState) error {
		m, err := incrementalPopulate(ls, s, populate)
		if err != nil {
			return err
		}
		var prior *read.Engine
		if s.prior != nil {
			prior = s.prior.Engine
		}
		return s.engine.ApplyMutationsWithPriorState(m, prior)
	})
}

// incrementalPopulate collects a cycle's changes: the incremental populate
// stage, a sub-stage of the populate stage.
func incrementalPopulate(ls listeners, s *WriteState, populate func(*IncrementalWriteState) error) (_ *write.Mutations, err error) {
	ls.fire(func(l any) {
		if il, ok := l.(IncrementalPopulateListener); ok {
			il.OnIncrementalPopulateStart(s.version)
		}
	})
	start := time.Now()
	m := s.engine.NewMutations()
	state := &IncrementalWriteState{engine: s.engine, mutations: m, version: s.version}
	defer func() {
		state.closed.Store(true)
		status := IncrementalPopulateStatus{Status: Status{Version: s.version, Err: err, Elapsed: time.Since(start)}}
		status.Removed, status.AddedOrModified = m.Counts()
		ls.fire(func(l any) {
			if il, ok := l.(IncrementalPopulateListener); ok {
				il.OnIncrementalPopulateComplete(status)
			}
		})
	}()
	if err := populate(state); err != nil {
		return nil, err
	}
	return m, nil
}

// IncrementalWriteState collects the changes of an incremental cycle
// (HollowProducer.Incremental.IncrementalWriteState). A record is given
// either as a struct, mapped as write.AddStruct maps it, or as a
// *write.FlatRecord. Changes are keyed by type and primary key; a later
// change to a key replaces an earlier one, except AddIfAbsent.
//
// It is safe for concurrent use, and must not be used after the populate
// callback returns.
type IncrementalWriteState struct {
	engine    *write.Engine
	mutations *write.Mutations
	version   int64
	closed    atomic.Bool
}

// ErrWriteStateClosed is returned when an IncrementalWriteState is used
// after its cycle's populate callback returned.
var ErrWriteStateClosed = errors.New("producer: write state used after the incremental populate stage of its cycle")

// Version returns the version the cycle produces.
func (s *IncrementalWriteState) Version() int64 { return s.version }

// Engine returns the write engine, for building flat records
// (write.NewFlatRecordWriter) against its data model.
func (s *IncrementalWriteState) Engine() *write.Engine { return s.engine }

// AddOrModify adds a record, replacing the record with the same primary key
// (and whatever only it referenced).
//
// A record whose type's primary key ends at a reference (a trailing "!") is
// refused, as Java refuses it: see [write.Mutations.AddOrModify].
func (s *IncrementalWriteState) AddOrModify(record any) error {
	f, err := s.flat(record)
	if err != nil {
		return err
	}
	return s.mutations.AddOrModify(f)
}

// AddIfAbsent adds a record unless the previous state has one with the same
// primary key, or this cycle already changed that key.
func (s *IncrementalWriteState) AddIfAbsent(record any) error {
	f, err := s.flat(record)
	if err != nil {
		return err
	}
	return s.mutations.AddIfAbsent(f)
}

// Delete removes the record with the same primary key as record.
func (s *IncrementalWriteState) Delete(record any) error {
	f, err := s.flat(record)
	if err != nil {
		return err
	}
	return s.mutations.DeleteRecord(f)
}

// DeleteKey removes the record with the given type and primary key values.
// Deleting a key the previous state does not have does nothing.
// A key path that ends at a reference takes the referenced ordinal, as a
// write.Ref.
func (s *IncrementalWriteState) DeleteKey(key write.RecordKey) error {
	if s.closed.Load() {
		return ErrWriteStateClosed
	}
	return s.mutations.Delete(key)
}

func (s *IncrementalWriteState) flat(record any) (*write.FlatRecord, error) {
	if s.closed.Load() {
		return nil, ErrWriteStateClosed
	}
	switch r := record.(type) {
	case *write.FlatRecord:
		if r == nil {
			return nil, errors.New("producer: nil flat record")
		}
		return r, nil
	case nil:
		return nil, errors.New("producer: nil record")
	}
	f, err := write.FlatRecordFromStruct(s.engine, record)
	if err != nil {
		return nil, fmt.Errorf("producer: %w", err)
	}
	return f, nil
}
