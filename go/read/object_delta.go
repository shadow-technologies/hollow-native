// SPDX-License-Identifier: Apache-2.0

package read

import "math/bits"

// applyObjectDelta returns the shard that results from applying d to from:
// records d adds are taken from the delta, records it removes are dropped,
// and every other record is copied. Runs of copied records are moved in bulk
// when the field widths do not change, as Java's fast delta path does.
//
// Unlike Java, which keeps a removed record's data until the next delta,
// removed data is dropped at once; only populated records are observable, so
// the result reads the same while holding less memory.
func applyObjectDelta(from *ObjectShard, d *objectDelta) ObjectShard {
	events := deltaEvents(&d.deltaOrdinals)
	if len(events) == 0 && d.data.MaxOrdinal == from.MaxOrdinal {
		return *from
	}
	b := newObjectBuilder(from, d, events)
	b.run(events)
	return b.finish()
}

// objectBuilder writes a new shard record by record, in ordinal order.
type objectBuilder struct {
	from, delta *ObjectShard
	additions   []int32
	out         ObjectShard
	written     []uint64 // bytes written per variable-length field
	// fast reports that every field keeps its width, so runs of records
	// are copied as one bit range.
	fast bool
	// fromMap and deltaMap say how a record of from, and of the delta, is
	// written in out.
	fromMap, deltaMap recordMap
	adjust            []uint64 // scratch: pointer adjustment per field
}

// recordMap describes how a record of one field layout is written in
// another: runs of fields whose bits are copied as they are, and the fields
// that are re-encoded one by one (variable-length pointers, fields whose
// width changes and fields the source does not carry).
type recordMap struct {
	runs   []bitRun
	fields []int
}

// bitRun is a range of n bits at offset src of a source record and dst of
// the target record.
type bitRun struct{ src, dst, n uint64 }

func newRecordMap(src, dst []fieldLayout) recordMap {
	var m recordMap
	for f := range dst {
		s, d := &src[f], &dst[f]
		if !s.present || d.isVar || s.bits != d.bits {
			m.fields = append(m.fields, f)
			continue
		}
		if s.bits == 0 {
			continue
		}
		if k := len(m.runs) - 1; k >= 0 && m.runs[k].src+m.runs[k].n == s.offset && m.runs[k].dst+m.runs[k].n == d.offset {
			m.runs[k].n += s.bits
		} else {
			m.runs = append(m.runs, bitRun{s.offset, d.offset, s.bits})
		}
	}
	return m
}

func newObjectBuilder(from *ObjectShard, d *objectDelta, events []int32) *objectBuilder {
	delta := &d.data
	n := len(from.fields)
	tMax := delta.MaxOrdinal
	// Copied records come from from's records [0, copyMax].
	copyMax := min(from.MaxOrdinal, tMax)

	layout := make([]fieldLayout, n)
	varData := make([][]byte, n)
	fast := true
	var offset uint64
	for f := range layout {
		src := &from.fields[f]
		width := src.bits
		if delta.fields[f].present {
			width = delta.fields[f].bits
		}
		if src.isVar {
			// Size the field's bytes exactly: what from keeps plus what the
			// delta adds.
			var total uint64
			if copyMax >= 0 {
				total = from.varEnd(copyMax, f)
			}
			for _, o := range events {
				if o > copyMax {
					break
				}
				total -= from.varEnd(o, f) - from.varStart(o, f)
			}
			if delta.fields[f].present && len(d.additions) > 0 {
				total += delta.varEnd(int32(len(d.additions)-1), f)
			}
			// A corrupt delta may declare a width too small for the data;
			// widen rather than truncate pointers.
			width = max(width, uint64(bits.Len64(total))+1)
			varData[f] = make([]byte, total)
		}
		layout[f] = makeFieldLayout(src.isVar, offset, width)
		offset += width
		fast = fast && width == src.bits
	}
	b := &objectBuilder{
		from:      from,
		delta:     delta,
		additions: d.additions,
		out:       shardFromLayout(tMax, layout, offset, newPackedArray(offset*uint64(tMax+1)), varData),
		written:   make([]uint64, n),
		fast:      fast,
		deltaMap:  newRecordMap(delta.fields, layout),
	}
	if !fast {
		b.fromMap = newRecordMap(from.fields, layout)
		b.adjust = make([]uint64, n)
	}
	return b
}

// run fills every target ordinal: events are the ordinals not copied from
// the old state (removed or added), ascending.
func (b *objectBuilder) run(events []int32) {
	tMax := b.out.MaxOrdinal
	fromEnd := b.from.MaxOrdinal + 1
	next, add := int32(0), 0
	fill := func(hi int32) { // ordinals [next, hi) are not events
		if c := min(hi, fromEnd); next < c {
			b.copyFrom(next, c)
			next = c
		}
		for ; next < hi; next++ {
			b.writeEmpty(next)
		}
	}
	for _, e := range events {
		if e > tMax {
			break
		}
		fill(e)
		if add < len(b.additions) && b.additions[add] == e {
			b.copyRecord(b.delta, &b.deltaMap, int32(add), e)
			add++
		} else {
			b.writeEmpty(e)
		}
		next = e + 1
	}
	fill(tMax + 1)
}

// copyFrom copies from's records [lo, hi) to the same ordinals. Their
// variable-length bytes are contiguous in from and stay contiguous, so they
// move in one copy per field and their pointers shift by a constant.
func (b *objectBuilder) copyFrom(lo, hi int32) {
	bpr := b.out.BitsPerRecord
	if b.fast {
		b.out.Fixed.copyBits(b.from.Fixed, uint64(lo)*bpr, uint64(lo)*bpr, uint64(hi-lo)*bpr)
	}
	for f := range b.out.fields {
		l := &b.out.fields[f]
		if !l.isVar {
			continue
		}
		start, end := b.from.varStart(lo, f), b.from.varEnd(hi-1, f)
		w := b.written[f]
		n := copy(b.out.VarData[f][w:], b.from.VarData[f][start:end])
		b.written[f] = w + uint64(n)
		if b.fast {
			b.out.Fixed.addMany(uint64(lo)*bpr+l.offset, l.bits, bpr, int64(w)-int64(start), int(hi-lo))
		} else {
			b.adjust[f] = w - start
		}
	}
	if b.fast {
		return
	}
	src, dst := b.from.Fixed, b.out.Fixed
	sbpr := b.from.BitsPerRecord
	for o := lo; o < hi; o++ {
		sb, db := uint64(o)*sbpr, uint64(o)*bpr
		for _, r := range b.fromMap.runs {
			dst.copyBits(src, sb+r.src, db+r.dst, r.n)
		}
		for _, f := range b.fromMap.fields {
			s, l := &b.from.fields[f], &b.out.fields[f]
			v := src.get(sb+s.offset, s.mask)
			switch {
			case l.isVar && v&s.nullBit != 0:
				v = (v&^s.nullBit + b.adjust[f]) | l.nullBit
			case l.isVar:
				v += b.adjust[f]
			case v == s.mask:
				v = l.mask
			}
			dst.set(db+l.offset, l.bits, v)
		}
	}
}

// copyRecord copies record rec of src (the delta, or a shard being
// resharded) to ordinal o as m describes, re-encoding nulls and pointers for
// the new widths.
func (b *objectBuilder) copyRecord(d *ObjectShard, m *recordMap, rec, o int32) {
	sb, db := uint64(rec)*d.BitsPerRecord, uint64(o)*b.out.BitsPerRecord
	for _, r := range m.runs {
		b.out.Fixed.copyBits(d.Fixed, sb+r.src, db+r.dst, r.n)
	}
	for _, f := range m.fields {
		l := &b.out.fields[f]
		s := &d.fields[f]
		at := db + l.offset
		if !s.present {
			b.writeNull(f, at)
			continue
		}
		v := d.Fixed.get(sb+s.offset, s.mask)
		if !l.isVar {
			if v == s.mask {
				v = l.mask
			}
			b.out.Fixed.set(at, l.bits, v)
			continue
		}
		if v&s.nullBit != 0 {
			b.writeNull(f, at)
			continue
		}
		start, end := d.varStart(rec, f), v
		w := b.written[f] + uint64(copy(b.out.VarData[f][b.written[f]:], d.VarData[f][start:end]))
		b.written[f] = w
		b.out.Fixed.set(at, l.bits, w)
	}
}

// writeNull writes a null field at bit offset at.
func (b *objectBuilder) writeNull(f int, at uint64) {
	l := &b.out.fields[f]
	if l.isVar {
		b.out.Fixed.set(at, l.bits, l.nullBit|b.written[f])
	} else {
		b.out.Fixed.set(at, l.bits, l.mask)
	}
}

// writeEmpty writes an unpopulated ordinal. Only the variable-length
// pointers matter: they keep the byte offsets non-decreasing.
func (b *objectBuilder) writeEmpty(o int32) {
	base := uint64(o) * b.out.BitsPerRecord
	for f := range b.out.fields {
		if l := &b.out.fields[f]; l.isVar {
			b.out.Fixed.set(base+l.offset, l.bits, l.nullBit|b.written[f])
		}
	}
}

func (b *objectBuilder) finish() ObjectShard { return b.out }
