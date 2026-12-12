// SPDX-License-Identifier: Apache-2.0

//! Bit-packed arrays, the storage every type state is made of (Java's
//! `FixedLengthElementArray`, "fixed-length data" in Hollow's terms), and
//! the bit sets of populated ordinals.
//!
//! An array is a sequence of 64-bit words. A value of `width` bits (0 to 64)
//! at bit offset `off` occupies bits `off .. off + width`, counted from the
//! least significant bit of word 0: it starts at bit `off & 63` of word
//! `off >> 6` and continues into the next word if it does not fit. A record
//! of an object type, for instance, is its fields' values one after the
//! other, and record `n` starts at bit `n * bits_per_record`.
//!
//! In a blob, an array is written as its word count (a varint `long`) and
//! then each word, big-endian.
//!
//! # In memory
//!
//! An array holds its words as bytes, each word little-endian, so that bit
//! `off` is bit `off & 7` of byte `off >> 3`. A value of up to 56 bits is
//! then always within the 8 bytes from the byte of its first bit, and
//! [`PackedArray::get`] reads it with one unaligned 8-byte load, a shift
//! and a mask, as Java does with `Unsafe`; a wider value takes a ninth
//! byte. On the read-all workload of the parity suite this took about 12%
//! less CPU than reading two aligned words and combining them, and an
//! `unsafe` read without the bounds check saved only 3% more.
//!
//! # Padding
//!
//! Every array is followed by two zero words (16 bytes) that are not part
//! of its data, so that the bytes a read loads exist for any value inside
//! the data, including a value of width 0 at its very end: a read makes
//! one bounds check and no other test. The padding is never written, so it
//! stays zero and reads at the end of the data return zero bits beyond it.

use std::io::Read;

use crate::blob::DecodeError;
use crate::encoding::{BlobInput, EAGER_ALLOC_LIMIT};

pub(crate) mod bitset;

/// The number of zero words after the data of every array.
pub(crate) const PADDING_WORDS: usize = 2;
/// The padding in bytes.
const PADDING_BYTES: usize = PADDING_WORDS * 8;

/// An all-ones mask of `width` bits (0 for a width of 0), for `width` up to
/// 64.
#[inline]
pub(crate) fn width_mask(width: u32) -> u64 {
    debug_assert!(width <= 64, "width {width} is more than 64 bits");
    // u64::MAX >> 64 would overflow: a width of 0 is handled apart.
    if width == 0 {
        0
    } else {
        u64::MAX >> (64 - width)
    }
}

/// The byte of bit `off`. On 64-bit targets `off >> 3` converts without a
/// check and is below 2^61, so adding the few bytes a read needs cannot
/// overflow.
#[inline]
fn byte_index(off: u64) -> usize {
    match usize::try_from(off >> 3) {
        Ok(i) => i,
        Err(_) => out_of_bounds(off),
    }
}

/// The `N` bytes from byte `i`, with one bounds check.
#[inline]
fn window<const N: usize>(bytes: &[u8], i: usize, off: u64) -> &[u8; N] {
    match bytes.get(i..i + N).and_then(|w| w.try_into().ok()) {
        Some(w) => w,
        None => out_of_bounds(off),
    }
}

#[inline]
fn window_mut<const N: usize>(bytes: &mut [u8], i: usize, off: u64) -> &mut [u8; N] {
    match bytes.get_mut(i..i + N).and_then(|w| w.try_into().ok()) {
        Some(w) => w,
        None => out_of_bounds(off),
    }
}

/// The 8 bytes at the start of `w` as a little-endian word.
#[inline]
fn le_word(w: &[u8]) -> u64 {
    let mut word = [0; 8];
    word.copy_from_slice(&w[..8]);
    u64::from_le_bytes(word)
}

#[cold]
#[inline(never)]
fn out_of_bounds(off: u64) -> ! {
    panic!("bit offset {off} is beyond the packed array")
}

/// Reads the `width`-bit value at bit `off` of padded little-endian words.
#[inline]
fn get_bits(bytes: &[u8], off: u64, width: u32) -> u64 {
    let i = byte_index(off);
    let shift = (off & 7) as u32;
    if width <= 56 {
        // shift + width <= 63: the value is in the 8 bytes from byte i, and
        // the mask needs no test for a width of 0.
        (le_word(window::<8>(bytes, i, off)) >> shift) & ((1 << width) - 1)
    } else {
        // The ninth byte's bits move up by 64 - shift, which is 64 when
        // shift is 0; shifting by 1 and then 63 - shift keeps every shift
        // below 64 and gives 0 in that case.
        let w = window::<9>(bytes, i, off);
        let value = (le_word(w) >> shift) | ((u64::from(w[8]) << 1) << (63 - shift));
        value & (u64::MAX >> (64 - width))
    }
}

/// An immutable bit-packed array: the form in which a state holds its data.
///
/// Its bytes are exactly the data and the padding, with no spare capacity,
/// since a state is held for a long time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PackedArray {
    /// The data words, little-endian, followed by [`PADDING_BYTES`] zeros.
    bytes: Box<[u8]>,
}

impl Default for PackedArray {
    /// An array with no data.
    fn default() -> Self {
        PackedArray {
            bytes: Box::new([0; PADDING_BYTES]),
        }
    }
}

impl PackedArray {
    /// The data, without the padding: the words, little-endian.
    fn data(&self) -> &[u8] {
        &self.bytes[..self.bytes.len() - PADDING_BYTES]
    }

    /// The number of data bits, a multiple of 64.
    pub(crate) fn bit_len(&self) -> u64 {
        self.data().len() as u64 * 8
    }

    /// The bytes the array holds, padding included.
    pub(crate) fn heap_size(&self) -> usize {
        self.bytes.len()
    }

    /// Returns the `width`-bit value (`width` at most 64) at bit `off`.
    ///
    /// The value must lie within the data (`off + width <= bit_len()`); a
    /// read beyond it returns padding bits or panics. It makes one bounds
    /// check and one unaligned load (two for a value of more than 56 bits).
    #[inline]
    pub(crate) fn get(&self, off: u64, width: u32) -> u64 {
        get_bits(&self.bytes, off, width)
    }

    /// A mutable copy of the array.
    pub(crate) fn copy_mut(&self) -> PackedArrayMut {
        PackedArrayMut {
            bytes: self.bytes.clone(),
        }
    }

    /// Reads an array in its blob form: a varint `long` word count, then the
    /// words, big-endian.
    pub(crate) fn read_from<R: Read>(input: &mut BlobInput<R>) -> Result<PackedArray, DecodeError> {
        let count = input.read_vlong()?;
        if count < 0 {
            return Err(DecodeError::Corrupt("negative fixed-length word count"));
        }
        let count = usize::try_from(count)
            .ok()
            .filter(|&n| n <= usize::MAX / 8 - PADDING_WORDS)
            .ok_or(DecodeError::Corrupt("fixed-length word count too large"))?;
        let mut bytes = Vec::with_capacity(((count + PADDING_WORDS) * 8).min(EAGER_ALLOC_LIMIT));
        input.read_le_words(count, &mut bytes)?;
        bytes.extend([0; PADDING_BYTES]);
        Ok(PackedArray {
            bytes: bytes.into_boxed_slice(),
        })
    }
}

impl PackedArray {
    /// The array of `values`, each written in `width` bits (at most 64),
    /// back to back: what setting them one by one into a
    /// [`PackedArrayMut`] gives, in one sequential pass.
    pub(crate) fn from_values(values: impl ExactSizeIterator<Item = u64>, width: u32) -> Self {
        let mask = width_mask(width);
        let data_bytes = usize::try_from((values.len() as u64 * u64::from(width)).div_ceil(64) * 8)
            .expect("packed array larger than memory");
        let mut bytes = Vec::with_capacity(data_bytes + PADDING_BYTES);
        // The bits not yet written, low bits first: `pending` of them.
        let (mut acc, mut pending) = (0u64, 0u32);
        for v in values {
            let v = v & mask;
            acc |= v << pending;
            if pending + width >= 64 {
                bytes.extend_from_slice(&acc.to_le_bytes());
                // The bits of `v` that did not fit (none when it ended the
                // word exactly).
                let written = 64 - pending;
                acc = if written == 64 { 0 } else { v >> written };
                pending = pending + width - 64;
            } else {
                pending += width;
            }
        }
        if pending > 0 {
            bytes.extend_from_slice(&acc.to_le_bytes());
        }
        debug_assert_eq!(bytes.len(), data_bytes);
        bytes.resize(data_bytes + PADDING_BYTES, 0);
        PackedArray {
            bytes: bytes.into_boxed_slice(),
        }
    }
}

/// A bit-packed array being built: a fixed number of zero-initialized bits
/// that can be set, copied and adjusted, then frozen into a [`PackedArray`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PackedArrayMut {
    /// The data words, little-endian, followed by [`PADDING_BYTES`] zeros.
    bytes: Box<[u8]>,
}

/// A vector of `len` zeros, or `None` when the memory cannot be had: the
/// allocation behind [`PackedArrayMut::try_new`], for any integer type.
///
/// The vector is allocated zeroed: the allocator hands out pages that are
/// zero until written, so the parts of a sparse array that stay zero cost
/// no time and no resident memory. Safe Rust has no fallible zeroed
/// allocation, so a size above [`EAGER_ALLOC_LIMIT`] bytes is first
/// reserved fallibly and released, so that a size read from untrusted data
/// that the allocator refuses outright is `None` rather than an abort.
/// (Memory another thread takes in between can still make the allocation
/// abort, as any allocation does when memory runs out.)
pub(crate) fn try_zeroed<T: Copy + Default>(len: usize) -> Option<Vec<T>> {
    if len.checked_mul(size_of::<T>())? > EAGER_ALLOC_LIMIT {
        Vec::<T>::new().try_reserve_exact(len).ok()?;
    }
    Some(vec![T::default(); len])
}

impl PackedArrayMut {
    /// A zeroed array able to hold `bit_len` bits (rounded up to whole
    /// words).
    pub(crate) fn new(bit_len: u64) -> Self {
        let data_bytes =
            usize::try_from(bit_len.div_ceil(64) * 8).expect("packed array larger than memory");
        PackedArrayMut {
            bytes: vec![0; data_bytes + PADDING_BYTES].into_boxed_slice(),
        }
    }

    /// A zeroed array able to hold `bit_len` bits, or `None` when the
    /// memory cannot be had.
    ///
    /// The array is allocated zeroed, as [`new`](PackedArrayMut::new) does,
    /// and fallibly ([`try_zeroed`]): the parts of a sparse array that stay
    /// zero cost no time and no resident memory.
    pub(crate) fn try_new(bit_len: u64) -> Option<Self> {
        let data_bytes = usize::try_from(bit_len.div_ceil(64).checked_mul(8)?).ok()?;
        let len = data_bytes.checked_add(PADDING_BYTES)?;
        Some(PackedArrayMut {
            bytes: try_zeroed(len)?.into_boxed_slice(),
        })
    }

    /// The number of data bits, a multiple of 64.
    pub(crate) fn bit_len(&self) -> u64 {
        (self.bytes.len() - PADDING_BYTES) as u64 * 8
    }

    /// The array, now immutable. No memory is copied.
    pub(crate) fn freeze(self) -> PackedArray {
        PackedArray { bytes: self.bytes }
    }

    /// Returns the `width`-bit value at bit `off`, as [`PackedArray::get`].
    #[inline]
    pub(crate) fn get(&self, off: u64, width: u32) -> u64 {
        get_bits(&self.bytes, off, width)
    }

    /// Stores the low `width` bits of `value` at bit `off`, replacing what
    /// was there. The value must lie within the data.
    #[inline]
    pub(crate) fn set(&mut self, off: u64, width: u32, value: u64) {
        self.check_range(off, u64::from(width));
        let shift = (off & 7) as u32;
        if width <= 56 {
            // shift + width <= 63: the 8 bytes from the value's first byte
            // hold it, and the mask needs no test for a width of 0.
            let mask = (1 << width) - 1;
            let w = window_mut::<8>(&mut self.bytes, byte_index(off), off);
            let word = (u64::from_le_bytes(*w) & !(mask << shift)) | ((value & mask) << shift);
            *w = word.to_le_bytes();
            return;
        }
        let mask = width_mask(width);
        let value = value & mask;
        let w = window_mut::<9>(&mut self.bytes, byte_index(off), off);
        let low = (le_word(&w[..]) & !(mask << shift)) | (value << shift);
        w[..8].copy_from_slice(&low.to_le_bytes());
        // The bits that spill into the ninth byte: none when the value fits
        // (both shifts total 64 - shift, kept below 64 as in get_bits).
        let spill = |bits: u64| ((bits >> 1) >> (63 - shift)) as u8;
        w[8] = (w[8] & !spill(mask)) | spill(value);
    }

    /// Adds `delta` (wrapping within the width) to `count` values of `width`
    /// bits, the first at bit `off` and the others every `stride` bits. This
    /// shifts the end offsets of variable-length data when data before them
    /// changes length.
    pub(crate) fn add_many(&mut self, off: u64, width: u32, stride: u64, delta: i64, count: u64) {
        if delta == 0 || width == 0 || count == 0 {
            return;
        }
        self.check_range(off, (count - 1) * stride + u64::from(width));
        let mut at = off;
        if width <= 56 {
            // One read and one write of the 8 bytes holding each value.
            let mask = (1u64 << width) - 1;
            for _ in 0..count {
                let shift = (at & 7) as u32;
                let w = window_mut::<8>(&mut self.bytes, byte_index(at), at);
                let word = u64::from_le_bytes(*w);
                let value = ((word >> shift) & mask).wrapping_add(delta as u64) & mask;
                *w = ((word & !(mask << shift)) | (value << shift)).to_le_bytes();
                at += stride;
            }
            return;
        }
        for _ in 0..count {
            let value = self.get(at, width).wrapping_add(delta as u64);
            self.set(at, width, value);
            at += stride;
        }
    }

    /// Repeats the `len` bits at bit `from` `times` more times right after
    /// them: a run of identical records written from the first one. It
    /// costs a read and a write per 64 bits of the run, whatever `len`,
    /// by doubling the part already written. The run must lie within the
    /// data.
    pub(crate) fn repeat(&mut self, from: u64, len: u64, times: u64) {
        let total = len * (times + 1);
        self.check_range(from, total);
        let mut done = len;
        while done < total {
            // Copy the first `n` bits written to the end of what is written:
            // the two ranges do not overlap.
            let n = done.min(total - done);
            let mut i = 0;
            while i < n {
                let k = (n - i).min(64) as u32;
                let v = self.get(from + i, k);
                self.set(from + done + i, k, v);
                i += u64::from(k);
            }
            done += n;
        }
    }

    /// Copies `n` bits from `src` at bit `src_off` to bit `dst_off`, for any
    /// alignment of the two. Both ranges must lie within their data.
    ///
    /// The destination is first brought to a word boundary; whole words are
    /// then copied, as bytes when the source is at a byte boundary and
    /// shifted into place otherwise; the remaining bits are set last.
    pub(crate) fn copy_bits(
        &mut self,
        src: &PackedArray,
        mut src_off: u64,
        mut dst_off: u64,
        mut n: u64,
    ) {
        self.check_range(dst_off, n);
        debug_assert!(
            src_off + n <= src.bit_len(),
            "source range beyond the array"
        );
        let head = (64 - (dst_off & 63)) & 63;
        if head != 0 {
            let k = head.min(n) as u32;
            self.set(dst_off, k, src.get(src_off, k));
            (src_off, dst_off, n) = (
                src_off + u64::from(k),
                dst_off + u64::from(k),
                n - u64::from(k),
            );
        }
        let words = (n >> 6) as usize;
        if words > 0 {
            let di = (dst_off >> 3) as usize;
            let dst = &mut self.bytes[di..di + words * 8];
            if src_off & 7 == 0 {
                let si = (src_off >> 3) as usize;
                dst.copy_from_slice(&src.bytes[si..si + words * 8]);
            } else {
                for (k, d) in dst.chunks_exact_mut(8).enumerate() {
                    let word = src.get(src_off + (k as u64) * 64, 64);
                    d.copy_from_slice(&word.to_le_bytes());
                }
            }
            let copied = (words as u64) << 6;
            (src_off, dst_off, n) = (src_off + copied, dst_off + copied, n & 63);
        }
        if n > 0 {
            self.set(dst_off, n as u32, src.get(src_off, n as u32));
        }
    }

    /// Checks in debug builds that bits `off .. off + n` lie within the data,
    /// so that the padding stays zero.
    #[inline]
    fn check_range(&self, off: u64, n: u64) {
        debug_assert!(
            off.checked_add(n).is_some_and(|end| end <= self.bit_len()),
            "bits {off}..+{n} beyond the {} bits of the array",
            self.bit_len()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoding::BlobOutput;
    use crate::test_util::Rng;

    /// A naive model: one byte per bit.
    struct Model(Vec<u8>);

    impl Model {
        fn get(&self, off: u64, width: u32) -> u64 {
            (0..width).fold(0, |v, i| {
                v | (u64::from(self.0[(off + u64::from(i)) as usize]) << i)
            })
        }

        fn set(&mut self, off: u64, width: u32, value: u64) {
            for i in 0..width {
                self.0[(off + u64::from(i)) as usize] = (value >> i & 1) as u8;
            }
        }
    }

    fn random_source(rng: &mut Rng, size: u64) -> (PackedArray, Model) {
        let mut array = PackedArrayMut::new(size);
        let mut model = Model(vec![0; size as usize]);
        for off in (0..size).step_by(64) {
            let width = (size - off).min(64) as u32;
            let value = rng.next_u64();
            array.set(off, width, value);
            model.set(off, width, value);
        }
        (array.freeze(), model)
    }

    /// Random operations of every width, offset and alignment agree with
    /// the model, and the padding stays zero.
    #[test]
    fn packed_array_matches_model() {
        let mut rng = Rng::new(12);
        for round in 0..200 {
            let size = rng.below(700);
            let mut array = PackedArrayMut::new(size);
            let mut model = Model(vec![0; size as usize]);
            for _ in 0..200 {
                let width = rng.below(65).min(size) as u32;
                let off = rng.below(size - u64::from(width) + 1);
                match rng.below(5) {
                    0 => {
                        let value = rng.next_u64();
                        array.set(off, width, value);
                        model.set(off, width, value);
                    }
                    1 => assert_eq!(
                        array.get(off, width),
                        model.get(off, width),
                        "get({off}, {width})"
                    ),
                    2 => {
                        let n = rng.below(size + 1);
                        let mut src_off = rng.below(size - n + 1);
                        let mut dst_off = rng.below(size - n + 1);
                        let mut n = n;
                        if rng.one_in(3) {
                            // Equally aligned offsets take the word-copy path.
                            src_off &= !63;
                            dst_off &= !63;
                            n = n.min(size - src_off.max(dst_off));
                        }
                        let (src, src_model) = random_source(&mut rng, size);
                        array.copy_bits(&src, src_off, dst_off, n);
                        let (s, d, n) = (src_off as usize, dst_off as usize, n as usize);
                        model.0[d..d + n].copy_from_slice(&src_model.0[s..s + n]);
                    }
                    3 if width > 0 => {
                        let stride = u64::from(width) + rng.below(8);
                        let mut count = rng.below(5);
                        while count > 0 && off + (count - 1) * stride + u64::from(width) > size {
                            count -= 1;
                        }
                        let delta = rng.below(1000) as i64 - 500;
                        array.add_many(off, width, stride, delta, count);
                        for k in 0..count {
                            let at = off + k * stride;
                            model.set(at, width, model.get(at, width).wrapping_add(delta as u64));
                        }
                    }
                    _ if width > 0 => {
                        // `len` may be wider than a word: records of any
                        // width.
                        let len =
                            u64::from(width) + rng.below(100).min(size - off - u64::from(width));
                        let times = rng.below((size - off) / len);
                        array.repeat(off, len, times);
                        for k in 1..=times {
                            for i in 0..len {
                                model.0[(off + k * len + i) as usize] = model.0[(off + i) as usize];
                            }
                        }
                    }
                    _ => {}
                }
            }
            let array = array.freeze();
            for off in 0..size {
                assert_eq!(
                    array.get(off, 1),
                    model.get(off, 1),
                    "round {round}: bit {off}"
                );
            }
            // Reads at the very end stay in bounds and see zero padding.
            assert_eq!(array.get(size, 0), 0);
            assert_eq!(array.get(array.bit_len(), 0), 0);
            assert_eq!(array.get(array.bit_len(), 64), 0);
            assert!(
                array.bytes[array.bytes.len() - PADDING_BYTES..]
                    .iter()
                    .all(|&b| b == 0)
            );
        }
    }

    #[test]
    fn widths_at_the_limits() {
        assert_eq!(width_mask(0), 0);
        assert_eq!(width_mask(1), 1);
        assert_eq!(width_mask(7), 0x7f);
        assert_eq!(width_mask(63), u64::MAX >> 1);
        assert_eq!(width_mask(64), u64::MAX);

        let mut array = PackedArrayMut::new(192);
        // A 64-bit value at every alignment, including word aligned, where
        // the shifts by 64 - shift would overflow if done directly.
        for shift in [0, 1, 63, 64, 65, 127, 128] {
            array.set(shift, 64, 0xdead_beef_0123_4567);
            assert_eq!(array.get(shift, 64), 0xdead_beef_0123_4567, "shift {shift}");
            array.set(shift, 64, 0);
        }
        assert!(array.freeze().data().iter().all(|&b| b == 0));
        // An empty array reads zero-width values.
        assert_eq!(PackedArray::default().get(0, 0), 0);
        assert_eq!(PackedArray::default().bit_len(), 0);
    }

    #[test]
    fn blob_form_round_trips() {
        let mut rng = Rng::new(13);
        let (array, _) = random_source(&mut rng, 1000);
        // As the write side writes it: the word count, then the words.
        let words: Vec<u64> = (0..array.bit_len() / 64)
            .map(|w| array.get(w * 64, 64))
            .collect();
        let mut out = BlobOutput::new(Vec::new());
        out.write_vlong(words.len() as i64).unwrap();
        out.write_words(&words).unwrap();
        let bytes = out.finish().unwrap();
        // 16 words: a one-byte count, then 8 bytes each.
        assert_eq!(bytes.len(), 1 + 16 * 8);
        assert_eq!(bytes[0], 16);
        assert_eq!(&bytes[1..9], &array.get(0, 64).to_be_bytes());
        let read = PackedArray::read_from(&mut BlobInput::new(&bytes[..])).unwrap();
        assert_eq!(read, array);
    }

    #[test]
    fn corrupt_blob_forms_are_refused() {
        let read = |bytes: &[u8]| PackedArray::read_from(&mut BlobInput::new(bytes));
        assert!(matches!(
            read(&[0x81, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f]),
            Err(DecodeError::Corrupt(_))
        ));
        // A count far beyond the data: fails at the end of the data.
        assert!(matches!(
            read(&[0xff, 0xff, 0xff, 0xff, 0x7f, 1, 2, 3]),
            Err(DecodeError::UnexpectedEof)
        ));
        assert!(matches!(
            read(&[2, 0, 0, 0, 0, 0, 0, 0, 1]),
            Err(DecodeError::UnexpectedEof)
        ));
        assert_eq!(read(&[0]).unwrap(), PackedArray::default());
    }

    /// Packing values in one pass gives what setting them one by one gives,
    /// at every width.
    #[test]
    fn from_values_packs_as_set_does() {
        let mut rng = crate::test_util::Rng::new(11);
        for width in 0..=64 {
            for len in [0, 1, 2, 63, 64, 65, 130] {
                let values: Vec<u64> = (0..len)
                    .map(|_| rng.next_u64() & width_mask(width))
                    .collect();
                let mut slow = PackedArrayMut::new(len * u64::from(width));
                for (i, &v) in values.iter().enumerate() {
                    slow.set(i as u64 * u64::from(width), width, v);
                }
                let fast = PackedArray::from_values(values.iter().copied(), width);
                assert_eq!(fast, slow.freeze(), "width {width}, {len} values");
            }
        }
    }
}
