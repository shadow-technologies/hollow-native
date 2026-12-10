// SPDX-License-Identifier: Apache-2.0

package read

import "math/bits"

// applyCollDelta returns the list, set or map shard that results from
// applying d to from. It mirrors applyObjectDelta: added records come from
// the delta, removed ones are dropped, the rest are copied, in bulk when the
// widths do not change. Set and map buckets are copied verbatim, so bucket
// order (which is observable) is preserved.
func applyCollDelta(from *collShard, d *collDelta) collShard {
	events := deltaEvents(&d.deltaOrdinals)
	if len(events) == 0 && d.data.maxOrdinal == from.maxOrdinal {
		return *from
	}
	delta := &d.data
	tMax := delta.maxOrdinal
	copyMax := min(from.maxOrdinal, tMax)

	// Exact unit count: what from keeps plus what the delta adds.
	var total uint64
	if copyMax >= 0 {
		total = from.end(copyMax)
	}
	for _, o := range events {
		if o > copyMax {
			break
		}
		total -= from.end(o) - from.start(o)
	}
	if n := len(d.additions); n > 0 {
		total += delta.end(int32(n - 1))
	}

	out := collShard{
		maxOrdinal: tMax,
		ptrBits:    max(delta.ptrBits, uint64(bits.Len64(total))),
		sizeBits:   delta.sizeBits,
		unitBits:   delta.unitBits,
		keyBits:    delta.keyBits,
		totalUnits: int64(total),
	}
	out.headers = newPackedArray(out.headerBits() * uint64(tMax+1))
	out.units = newPackedArray(out.unitBits * total)
	b := collBuilder{from: from, delta: delta, out: &out,
		fast: from.ptrBits == out.ptrBits && from.sizeBits == out.sizeBits && from.unitBits == out.unitBits && from.keyBits == out.keyBits}

	fromEnd := from.maxOrdinal + 1
	next, add := int32(0), 0
	fill := func(hi int32) { // ordinals [next, hi) are not events
		if c := min(hi, fromEnd); next < c {
			b.copyFrom(next, c)
			next = c
		}
		for ; next < hi; next++ {
			b.writeHeader(next, 0)
		}
	}
	for _, e := range events {
		if e > tMax {
			break
		}
		fill(e)
		if add < len(d.additions) && d.additions[add] == e {
			b.copyDelta(int32(add), e)
			add++
		} else {
			b.writeHeader(e, 0)
		}
		next = e + 1
	}
	fill(tMax + 1)
	return out
}

// collBuilder writes a new collection shard in ordinal order.
type collBuilder struct {
	from, delta *collShard
	out         *collShard
	written     uint64 // units written so far
	fast        bool
}

// writeHeader writes ordinal o's end pointer (the units written so far) and
// size.
func (b *collBuilder) writeHeader(o int32, size uint64) {
	at := uint64(o) * b.out.headerBits()
	b.out.headers.set(at, b.out.ptrBits, b.written)
	if b.out.sizeBits > 0 {
		b.out.headers.set(at+b.out.ptrBits, b.out.sizeBits, size)
	}
}

// copyFrom copies from's records [lo, hi) to the same ordinals. Their units
// are contiguous in from and stay contiguous, so they move as one range and
// their end pointers shift by a constant; only fields whose width changes
// are re-encoded one by one.
func (b *collBuilder) copyFrom(lo, hi int32) {
	from, out := b.from, b.out
	start, end := from.start(lo), from.end(hi-1)
	w0 := b.written
	n := min(end-start, uint64(out.totalUnits)-w0)
	b.written += n
	if from.unitBits == out.unitBits && from.keyBits == out.keyBits {
		out.units.copyBits(from.units, start*out.unitBits, w0*out.unitBits, n*out.unitBits)
	} else {
		sm := widthMask(from.unitBits)
		for i := range n {
			v := from.units.get((start+i)*from.unitBits, sm)
			out.units.set((w0+i)*out.unitBits, out.unitBits, translateUnit(v, from, out))
		}
	}
	if b.fast {
		hb := out.headerBits()
		out.headers.copyBits(from.headers, uint64(lo)*hb, uint64(lo)*hb, uint64(hi-lo)*hb)
		out.headers.addMany(uint64(lo)*hb, out.ptrBits, hb, int64(w0)-int64(start), int(hi-lo))
		return
	}
	// Pointers past the declared total (only in a corrupt delta) are
	// clamped to it, as the units are.
	limit := w0 + n
	pm, sm := widthMask(from.ptrBits), widthMask(from.sizeBits)
	shb, dhb := from.headerBits(), out.headerBits()
	for o := lo; o < hi; o++ {
		at := uint64(o) * shb
		e := min(from.headers.get(at, pm)-start+w0, limit)
		dat := uint64(o) * dhb
		out.headers.set(dat, out.ptrBits, e)
		if out.sizeBits > 0 {
			out.headers.set(dat+out.ptrBits, out.sizeBits, from.headers.get(at+from.ptrBits, sm))
		}
	}
}

// copyRecord copies record rec of src to ordinal o one unit at a time,
// re-encoding units for the new widths.
func (b *collBuilder) copyRecord(src *collShard, rec, o int32) {
	out := b.out
	m := widthMask(src.unitBits)
	for i := src.start(rec); i < src.end(rec) && b.written < uint64(out.totalUnits); i++ {
		v := src.units.get(i*src.unitBits, m)
		out.units.set(b.written*out.unitBits, out.unitBits, translateUnit(v, src, out))
		b.written++
	}
	b.writeHeader(o, src.size(rec))
}

// copyDelta copies the delta's record rec to ordinal o. The new shard has
// the delta's unit width, so the buckets are copied as they are.
func (b *collBuilder) copyDelta(rec, o int32) {
	d, out := b.delta, b.out
	start, end := d.start(rec), d.end(rec)
	n := min(end-start, uint64(out.totalUnits)-b.written)
	out.units.copyBits(d.units, start*d.unitBits, b.written*out.unitBits, n*out.unitBits)
	b.written += n
	b.writeHeader(o, d.size(rec))
}
