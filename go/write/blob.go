// SPDX-License-Identifier: Apache-2.0

package write

import (
	"bufio"
	"bytes"
	"encoding/binary"
	"fmt"
	"io"
	"slices"

	"github.com/shadow-technologies/hollow-native/go/blob"
	"github.com/shadow-technologies/hollow-native/go/internal/javadata"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// WriteSnapshot writes a snapshot of the state being produced
// (HollowBlobWriter.writeSnapshot). After the first blob of a cycle the
// engine stops accepting records until PrepareForNextCycle.
func (e *Engine) WriteSnapshot(w io.Writer) error {
	if err := e.prepareForWrite(); err != nil {
		return err
	}
	types := e.orderedTypes()
	return e.finishWrite(writeBlob(w, blobHeader{origin: e.previousTag, destination: e.nextTag, tags: e.headerTags, types: types},
		func(bw *blobWriter, ts *typeState) error { return ts.writeSnapshotSection(bw) }))
}

// WriteHeader writes a header blob of the state being produced: the blob
// header a snapshot starts with, followed by the number of types, without
// any records (HollowBlobWriter.writeHeader).
func (e *Engine) WriteHeader(w io.Writer) error {
	if err := e.prepareForWrite(); err != nil {
		return err
	}
	out, flush := bufferedWriter(w)
	bw := &blobWriter{w: out}
	types := e.orderedTypes()
	writeHeader(bw, blobHeader{origin: e.previousTag, destination: e.nextTag, tags: e.headerTags, types: types})
	bw.varInt(int32(len(types)))
	if bw.err != nil {
		return bw.err
	}
	return e.finishWrite(flush())
}

// WriteDelta writes the delta from the previous state to the state being
// produced (HollowBlobWriter.writeDelta). Only types whose records changed
// are included.
func (e *Engine) WriteDelta(w io.Writer) error {
	return e.writeDelta(w, false)
}

// WriteReverseDelta writes the delta from the state being produced back to
// the previous state (HollowBlobWriter.writeReverseDelta).
func (e *Engine) WriteReverseDelta(w io.Writer) error {
	return e.writeDelta(w, true)
}

func (e *Engine) writeDelta(w io.Writer, reverse bool) error {
	if err := e.prepareForWrite(); err != nil {
		return err
	}
	var changed []*typeState
	for _, ts := range e.orderedTypes() {
		if ts.hasChangedSinceLastCycle() {
			changed = append(changed, ts)
		}
	}
	h := blobHeader{origin: e.previousTag, destination: e.nextTag, tags: e.headerTags, types: changed}
	if reverse {
		h = blobHeader{origin: e.nextTag, destination: e.previousTag, tags: e.previousHeaderTags, types: changed}
	}
	return e.finishWrite(writeBlob(w, h, func(bw *blobWriter, ts *typeState) error {
		d := newDeltaSpec(ts.plan, ts.ords, &ts.previous, &ts.current)
		if reverse {
			d = newDeltaSpec(ts.revPlan, ts.ords, &ts.current, &ts.previous)
		}
		return ts.writeDeltaSection(bw, d)
	}))
}

// prepareForWrite ends the adding phase of the cycle and computes every
// type's write plan (HollowWriteStateEngine.prepareForWrite).
func (e *Engine) prepareForWrite() error {
	// A write after one that an add overlapped fails early. (The flag
	// cannot be set before the cycle's first write: see refuse.)
	if e.overlapped.Load() {
		return ErrAddDuringWrite
	}
	e.stopAdds()
	for _, ts := range e.orderedTypes() {
		if err := ts.prepare(); err != nil {
			return fmt.Errorf("prepare type %s for writing: %w", ts.schema.Name, err)
		}
	}
	return nil
}

func (e *Engine) orderedTypes() []*typeState {
	e.mu.RLock()
	defer e.mu.RUnlock()
	return slices.Clone(e.order)
}

type blobHeader struct {
	origin, destination int64
	tags                map[string]string
	types               []*typeState
}

// writeBlob writes a blob header followed by one section per type.
func writeBlob(w io.Writer, h blobHeader, section func(*blobWriter, *typeState) error) error {
	out, flush := bufferedWriter(w)
	bw := &blobWriter{w: out}
	writeHeader(bw, h)
	bw.varInt(int32(len(h.types)))
	for _, ts := range h.types {
		if bw.err != nil {
			break
		}
		if err := schema.WriteBinary(bw, ts.schema); err != nil {
			return fmt.Errorf("write schema %s: %w", ts.schema.Name, err)
		}
		if err := section(bw, ts); err != nil {
			return fmt.Errorf("write type %s: %w", ts.schema.Name, err)
		}
	}
	if bw.err != nil {
		return bw.err
	}
	return flush()
}

func bufferedWriter(w io.Writer) (io.Writer, func() error) {
	switch w.(type) {
	case *bytes.Buffer, *bufio.Writer:
		return w, func() error { return nil }
	}
	b := bufio.NewWriterSize(w, 1<<16)
	return b, b.Flush
}

// writeHeader writes the blob header (HollowBlobHeaderWriter.writeHeader).
// Header tags are written in name order so blobs are reproducible.
func writeHeader(bw *blobWriter, h blobHeader) {
	bw.int32(blob.HeaderVersion)
	bw.int64(h.origin)
	bw.int64(h.destination)
	var schemas bytes.Buffer
	sw := &blobWriter{w: &schemas}
	sw.varInt(int32(len(h.types)))
	for _, ts := range h.types {
		if err := schema.WriteBinary(&schemas, ts.schema); err != nil && bw.err == nil {
			bw.err = err
		}
	}
	bw.varInt(int32(schemas.Len() + 1))
	bw.write(schemas.Bytes())
	bw.varInt(0) // forward-compatibility envelope: nothing to skip
	names := make([]string, 0, len(h.tags))
	for name := range h.tags {
		names = append(names, name)
	}
	slices.Sort(names)
	bw.scratch = binary.BigEndian.AppendUint16(bw.scratch[:0], uint16(len(names)))
	bw.write(bw.scratch)
	for _, name := range names {
		if bw.err != nil {
			return
		}
		if err := javadata.WriteUTF(bw, name); err != nil {
			bw.err = err
			return
		}
		if err := javadata.WriteUTF(bw, h.tags[name]); err != nil {
			bw.err = err
			return
		}
	}
}

// Write lets schema and string encoders write through a blobWriter.
func (w *blobWriter) Write(p []byte) (int, error) {
	w.write(p)
	if w.err != nil {
		return 0, w.err
	}
	return len(p), nil
}

// WriteByte implements io.ByteWriter.
func (w *blobWriter) WriteByte(c byte) error {
	w.write([]byte{c})
	return w.err
}

// writeNumShards writes the forward-compatible shard count block
// (HollowBlobWriter.writeNumShards).
func writeNumShards(bw *blobWriter, numShards int32) {
	bw.varInt(int32(1 + varUintSize(uint64(numShards))))
	bw.varInt(0)
	bw.varInt(numShards)
}

func (ts *typeState) writeSnapshotSection(bw *blobWriter) error {
	plan := ts.plan
	writeNumShards(bw, plan.numShards)
	if plan.numShards > 1 {
		bw.varInt(plan.maxOrdinal)
	}
	if ts.schema.Kind == schema.ObjectKind {
		w := &objectShardWriter{layout: ts.layout, plan: plan.object}
		for shard := range plan.numShards {
			ts.writeObjectSnapshotShard(bw, w, shard)
		}
	} else {
		hasher, err := ts.engine.collectionHasher(ts)
		if err != nil {
			return err
		}
		w := &collectionShardWriter{ts: ts, plan: plan, hasher: hasher}
		for shard := range plan.numShards {
			ts.writeCollectionSnapshotShard(bw, w, shard)
		}
	}
	words := ts.current.trimmedWords()
	bw.int32(int32(len(words)))
	bw.longs(words)
	return bw.err
}

func (ts *typeState) writeDeltaSection(bw *blobWriter, d *deltaSpec) error {
	plan := d.plan
	writeNumShards(bw, plan.numShards)
	if plan.numShards > 1 {
		bw.varInt(plan.maxOrdinal)
	}
	if ts.schema.Kind == schema.ObjectKind {
		w := &objectShardWriter{layout: ts.layout, plan: plan.object}
		for shard := range plan.numShards {
			ts.writeObjectDeltaShard(bw, w, d, shard)
		}
		return bw.err
	}
	hasher, err := ts.engine.collectionHasher(ts)
	if err != nil {
		return err
	}
	w := &collectionShardWriter{ts: ts, plan: plan, hasher: hasher}
	for shard := range plan.numShards {
		ts.writeCollectionDeltaShard(bw, w, d, shard)
	}
	return bw.err
}

// collectionHasher returns the key hasher of a hashed set or map, or nil.
func (e *Engine) collectionHasher(ts *typeState) (*keyHasher, error) {
	switch ts.schema.Kind {
	case schema.SetKind:
		return e.newKeyHasher(ts.schema.Element, ts.schema.HashKey)
	case schema.MapKind:
		return e.newKeyHasher(ts.schema.Key, ts.schema.HashKey)
	}
	return nil, nil
}
