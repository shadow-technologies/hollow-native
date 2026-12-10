// SPDX-License-Identifier: Apache-2.0

package write

import (
	"encoding/binary"
	"fmt"
	"math"

	"github.com/shadow-technologies/hollow-native/go/schema"
)

// objectLayout is the per-schema data shared by object records and the
// object blob writer.
type objectLayout struct {
	schema schema.Schema
	types  []schema.FieldType
	index  map[string]int
}

func newObjectLayout(s schema.Schema) *objectLayout {
	l := &objectLayout{schema: s, types: make([]schema.FieldType, len(s.Fields)), index: make(map[string]int, len(s.Fields))}
	for i, f := range s.Fields {
		l.types[i] = f.Type
		l.index[f.Name] = i
	}
	return l
}

// ObjectRecord builds one record of an object type, the Go counterpart of
// Java's HollowObjectWriteRecord. Set the fields that are not null, add the
// record with Engine.AddObject, then Reset it and reuse it for the next
// record; a record allocates nothing once its buffers have grown.
//
// Setting an unknown field or a value of the wrong type records an error,
// which AddObject (and Err) report; the remaining calls are ignored until
// Reset.
type ObjectRecord struct {
	layout *objectLayout
	values [][]byte
	isSet  []bool
	err    error
	buf    []byte
	bound  *typeState
}

// NewObjectRecord returns an empty record of an object schema.
func NewObjectRecord(s schema.Schema) (*ObjectRecord, error) {
	if s.Kind != schema.ObjectKind {
		return nil, fmt.Errorf("type %s is a %v, not an object", s.Name, s.Kind)
	}
	if err := s.Validate(); err != nil {
		return nil, err
	}
	return newObjectRecord(newObjectLayout(s)), nil
}

func newObjectRecord(l *objectLayout) *ObjectRecord {
	return &ObjectRecord{layout: l, values: make([][]byte, len(l.types)), isSet: make([]bool, len(l.types))}
}

// Schema returns the record's schema.
func (r *ObjectRecord) Schema() schema.Schema { return r.layout.schema }

// Reset clears every field to null and forgets any recorded error.
func (r *ObjectRecord) Reset() {
	clear(r.isSet)
	r.err = nil
}

// Err returns the first error recorded since the last Reset.
func (r *ObjectRecord) Err() error { return r.err }

// SetNull sets a field to null.
func (r *ObjectRecord) SetNull(field string) {
	if i := r.field(field, ""); i >= 0 {
		r.isSet[i] = false
	}
}

// SetInt sets an int field. math.MinInt32 is Hollow's null sentinel and
// sets the field to null, as in Java.
func (r *ObjectRecord) SetInt(field string, v int32) {
	if i := r.field(field, schema.Int); i >= 0 {
		r.setInt(i, v)
	}
}

// SetLong sets a long field. math.MinInt64 sets the field to null.
func (r *ObjectRecord) SetLong(field string, v int64) {
	if i := r.field(field, schema.Long); i >= 0 {
		r.setLong(i, v)
	}
}

// SetFloat sets a float field. NaN is stored as Java's canonical NaN.
func (r *ObjectRecord) SetFloat(field string, v float32) {
	if i := r.field(field, schema.Float); i >= 0 {
		r.setFloat(i, v)
	}
}

// SetDouble sets a double field. NaN is stored as Java's canonical NaN.
func (r *ObjectRecord) SetDouble(field string, v float64) {
	if i := r.field(field, schema.Double); i >= 0 {
		r.setDouble(i, v)
	}
}

// SetBoolean sets a boolean field.
func (r *ObjectRecord) SetBoolean(field string, v bool) {
	if i := r.field(field, schema.Boolean); i >= 0 {
		r.setBoolean(i, v)
	}
}

// SetString sets a string field.
func (r *ObjectRecord) SetString(field string, v string) {
	if i := r.field(field, schema.String); i >= 0 {
		r.setString(i, v)
	}
}

// SetBytes sets a bytes field; a nil slice sets it to null.
func (r *ObjectRecord) SetBytes(field string, v []byte) {
	if i := r.field(field, schema.Bytes); i >= 0 {
		r.setBytes(i, v)
	}
}

// SetReference sets a reference field to the ordinal of a record of the
// referenced type. A negative ordinal sets the field to null.
func (r *ObjectRecord) SetReference(field string, ordinal int32) {
	if i := r.field(field, schema.Reference); i >= 0 {
		r.setReference(i, ordinal)
	}
}

// field resolves a field name, checking its type unless want is empty.
func (r *ObjectRecord) field(name string, want schema.FieldType) int {
	if r.err != nil {
		return -1
	}
	i, ok := r.layout.index[name]
	if !ok {
		r.err = fmt.Errorf("type %s has no field %s", r.layout.schema.Name, name)
		return -1
	}
	if want != "" && r.layout.types[i] != want {
		r.err = fmt.Errorf("field %s.%s is %s, not %s", r.layout.schema.Name, name, r.layout.types[i], want)
		return -1
	}
	return i
}

func (r *ObjectRecord) value(i int) []byte {
	r.isSet[i] = true
	return r.values[i][:0]
}

func (r *ObjectRecord) setInt(i int, v int32) {
	if v == math.MinInt32 {
		r.isSet[i] = false
		return
	}
	r.values[i] = appendVarUint(r.value(i), uint64(zigZagInt(v)))
}

func (r *ObjectRecord) setLong(i int, v int64) {
	if v == math.MinInt64 {
		r.isSet[i] = false
		return
	}
	r.values[i] = appendVarUint(r.value(i), zigZagLong(v))
}

func (r *ObjectRecord) setFloat(i int, v float32) {
	r.values[i] = binary.BigEndian.AppendUint32(r.value(i), floatBits(v))
}

func (r *ObjectRecord) setDouble(i int, v float64) {
	r.values[i] = binary.BigEndian.AppendUint64(r.value(i), doubleBits(v))
}

func (r *ObjectRecord) setBoolean(i int, v bool) {
	b := byte(0)
	if v {
		b = 1
	}
	r.values[i] = append(r.value(i), b)
}

func (r *ObjectRecord) setString(i int, v string) {
	r.values[i] = appendHollowString(r.value(i), v)
}

func (r *ObjectRecord) setBytes(i int, v []byte) {
	if v == nil {
		r.isSet[i] = false
		return
	}
	r.values[i] = append(r.value(i), v...)
}

func (r *ObjectRecord) setReference(i int, ordinal int32) {
	if ordinal < 0 {
		r.isSet[i] = false
		return
	}
	r.values[i] = appendVarUint(r.value(i), uint64(ordinal))
}

// serialize writes the record in Hollow's record format into r.buf.
func (r *ObjectRecord) serialize() []byte {
	b := r.buf[:0]
	for i, t := range r.layout.types {
		if !r.isSet[i] {
			b = appendNull(b, t)
			continue
		}
		if t == schema.String || t == schema.Bytes {
			b = appendVarUint(b, uint64(len(r.values[i])))
		}
		b = append(b, r.values[i]...)
	}
	r.buf = b
	return b
}

func appendNull(b []byte, t schema.FieldType) []byte {
	switch t {
	case schema.Float:
		return binary.BigEndian.AppendUint32(b, NullFloatBits)
	case schema.Double:
		return binary.BigEndian.AppendUint64(b, NullDoubleBits)
	default:
		return append(b, nullByte)
	}
}

// AddObject adds a record to the state being produced and returns its
// ordinal. An identical record already added (in this cycle, or in the
// previous one) yields the same ordinal.
func (e *Engine) AddObject(r *ObjectRecord) (int32, error) {
	return e.addObject(r, e.phase.Load())
}

// addObject is AddObject for an add that started in the given phase of the
// engine's cycle (see typeState.addIn).
func (e *Engine) addObject(r *ObjectRecord, phase uint64) (int32, error) {
	if r.err != nil {
		return -1, r.err
	}
	ts := r.bound
	if ts == nil || ts.engine != e {
		var err error
		if ts, err = e.acceptingType(r.layout.schema.Name); err != nil {
			return -1, err
		}
		if !schemasEqual(ts.schema, r.layout.schema) {
			return -1, fmt.Errorf("record schema for %s differs from the registered schema", ts.schema.Name)
		}
		r.bound = ts
	}
	return ts.addIn(r.serialize(), phase)
}

// NewObjectRecord returns an empty record of a registered object type.
func (e *Engine) NewObjectRecord(typeName string) (*ObjectRecord, error) {
	ts := e.typeState(typeName)
	if ts == nil {
		return nil, fmt.Errorf("type %s is not registered", typeName)
	}
	if ts.layout == nil {
		return nil, fmt.Errorf("type %s is a %v, not an object", typeName, ts.schema.Kind)
	}
	r := newObjectRecord(ts.layout)
	r.bound = ts
	return r, nil
}

// skipField returns the position after the field of type t at pos.
func skipField(rec []byte, pos int, t schema.FieldType) int {
	switch t {
	case schema.Boolean:
		return pos + 1
	case schema.Float:
		return pos + 4
	case schema.Double:
		return pos + 8
	case schema.String, schema.Bytes:
		if rec[pos] == nullByte {
			return pos + 1
		}
		n, p := readVarUint(rec, pos)
		return p + int(n)
	default:
		if rec[pos] == nullByte {
			return pos + 1
		}
		_, p := readVarUint(rec, pos)
		return p
	}
}

// objectPlan holds the per-field bit widths of an object type's fixed-length
// data (Java's FieldStatistics).
type objectPlan struct {
	bits          []int
	offsets       []uint64
	nullValue     []uint64
	bitsPerRecord uint64
}

// computePlan gathers field statistics over the records and returns them
// with the projected size of the type, used to choose a shard count.
func (l *objectLayout) computePlan(src recordSource, maxOrdinal int32) (*objectPlan, int64) {
	n := len(l.types)
	p := &objectPlan{bits: make([]int, n), offsets: make([]uint64, n), nullValue: make([]uint64, n)}
	totalVar := make([]int64, n)
	forEachRecord(src, func(_ int32, rec []byte) {
		pos := 0
		for i, t := range l.types {
			switch t {
			case schema.Boolean:
				p.bits[i] = max(p.bits[i], 2)
				pos++
			case schema.Float:
				p.bits[i] = 32
				pos += 4
			case schema.Double:
				p.bits[i] = 64
				pos += 8
			case schema.String, schema.Bytes:
				if rec[pos] == nullByte {
					p.bits[i] = max(p.bits[i], 1)
					pos++
					continue
				}
				v, next := readVarUint(rec, pos)
				totalVar[i] += int64(v)
				pos = next + int(v)
			default:
				if rec[pos] == nullByte {
					p.bits[i] = max(p.bits[i], 1)
					pos++
					continue
				}
				v, next := readVarUint(rec, pos)
				p.bits[i] = max(p.bits[i], bitsFor(v+1))
				pos = next
			}
		}
	})
	var total int64
	for i, t := range l.types {
		if t == schema.String || t == schema.Bytes {
			p.bits[i] = bitsFor(uint64(totalVar[i])+1) + 1
		}
		if p.bits[i] == 64 {
			p.nullValue[i] = math.MaxUint64
		} else {
			p.nullValue[i] = 1<<uint(p.bits[i]) - 1
		}
		p.offsets[i] = p.bitsPerRecord
		p.bitsPerRecord += uint64(p.bits[i])
		total += totalVar[i]
	}
	projected := int64(p.bitsPerRecord)*int64(maxOrdinal+1)/8 + total
	return p, projected
}

// objectShardWriter encodes records into one shard's fixed and var-length
// data.
type objectShardWriter struct {
	layout *objectLayout
	plan   *objectPlan
	fixed  fixedBits
	vars   [][]byte
	offset uint64
}

func (w *objectShardWriter) reset(numRecords int) {
	w.fixed.reset(uint64(numRecords) * w.plan.bitsPerRecord)
	if w.vars == nil {
		w.vars = make([][]byte, len(w.layout.types))
	}
	for i := range w.vars {
		w.vars[i] = w.vars[i][:0]
	}
	w.offset = 0
}

// addRecord encodes one record (HollowObjectTypeWriteState.addRecord).
func (w *objectShardWriter) addRecord(rec []byte) {
	p := w.plan
	pos := 0
	for i, t := range w.layout.types {
		off := w.offset + p.offsets[i]
		bits := p.bits[i]
		switch t {
		case schema.Boolean:
			if rec[pos] == nullByte {
				w.fixed.set(off, 2, 3)
			} else {
				w.fixed.set(off, 2, uint64(rec[pos]))
			}
			pos++
		case schema.Float:
			w.fixed.set(off, 32, uint64(binary.BigEndian.Uint32(rec[pos:])))
			pos += 4
		case schema.Double:
			w.fixed.set(off, 64, binary.BigEndian.Uint64(rec[pos:]))
			pos += 8
		case schema.String, schema.Bytes:
			if rec[pos] == nullByte {
				w.fixed.set(off, bits, uint64(len(w.vars[i]))|1<<uint(bits-1))
				pos++
				continue
			}
			n, next := readVarUint(rec, pos)
			end := next + int(n)
			w.vars[i] = append(w.vars[i], rec[next:end]...)
			w.fixed.set(off, bits, uint64(len(w.vars[i])))
			pos = end
		default:
			if rec[pos] == nullByte {
				w.fixed.set(off, bits, p.nullValue[i])
				pos++
				continue
			}
			v, next := readVarUint(rec, pos)
			w.fixed.set(off, bits, v)
			pos = next
		}
	}
	w.offset += p.bitsPerRecord
}

// addEmpty encodes an unpopulated ordinal of a snapshot: only the var-length
// end offsets, so the next record's data starts where it should
// (HollowObjectTypeWriteState.addNullRecord).
func (w *objectShardWriter) addEmpty() {
	for i, t := range w.layout.types {
		if t == schema.String || t == schema.Bytes {
			w.fixed.set(w.offset+w.plan.offsets[i], w.plan.bits[i], uint64(len(w.vars[i])))
		}
	}
	w.offset += w.plan.bitsPerRecord
}

func (w *objectShardWriter) writeData(bw *blobWriter) {
	for i := range w.layout.types {
		bw.varInt(int32(w.plan.bits[i]))
	}
	bw.fixedLongs(w.fixed.words[:numLongs(w.offset)])
	for i := range w.layout.types {
		bw.bytesWithLength(w.vars[i])
	}
}

func (ts *typeState) writeObjectSnapshotShard(bw *blobWriter, w *objectShardWriter, shard int32) {
	plan := ts.plan
	shardMax := plan.shardMaxOrdinal(shard)
	bw.varInt(shardMax)
	w.reset(int(shardMax + 1))
	for k := int32(0); k <= shardMax; k++ {
		ordinal := k*plan.numShards + shard
		if ts.current.get(ordinal) {
			w.addRecord(ts.ords.record(ordinal))
		} else {
			w.addEmpty()
		}
	}
	w.writeData(bw)
}

func (ts *typeState) writeObjectDeltaShard(bw *blobWriter, w *objectShardWriter, d *deltaSpec, shard int32) {
	plan := d.plan
	bw.varInt(plan.shardMaxOrdinal(shard))
	removed, added, count := d.shardOrdinals(shard)
	bw.bytesWithLength(removed)
	bw.bytesWithLength(added)
	w.reset(count)
	d.forEachAdded(shard, func(ordinal int32) {
		w.addRecord(d.records.record(ordinal))
	})
	w.writeData(bw)
}
