// SPDX-License-Identifier: Apache-2.0

//! Arrays of unsigned values of one bit width, packed back to back: the
//! form of every table of the indexes, as of Hollow's fixed-length data.

use crate::packed::{PADDING_WORDS, PackedArray, PackedArrayMut};

/// The bits of padding after the data of every array.
pub(super) const PADDING_BITS: u64 = PADDING_WORDS as u64 * 64;

/// The number of bits needed to write `v`.
#[inline]
pub(super) fn bits_for(v: u64) -> u32 {
    u64::BITS - v.leading_zeros()
}

/// An immutable array of values of `width` bits.
#[derive(Debug)]
pub(super) struct Packed {
    data: PackedArray,
    width: u32,
}

impl Packed {
    /// Value `i`, which is below the array's length.
    #[inline]
    pub(super) fn get(&self, i: u64) -> u64 {
        self.data.get(i * u64::from(self.width), self.width)
    }

    /// Unpack several consecutive ordinals per load. The narrow read
    /// handles up to 56 bits at any bit offset without a second load.
    #[inline]
    pub(super) fn fold_ordinals<B>(
        &self,
        start: u64,
        len: usize,
        init: B,
        f: impl FnMut(B, u64) -> B,
    ) -> B {
        debug_assert!(self.width <= 32);
        match self.width {
            0..=14 => self.fold_chunks::<4, B>(start, len, init, f),
            15..=18 => self.fold_chunks::<3, B>(start, len, init, f),
            19..=28 => self.fold_chunks::<2, B>(start, len, init, f),
            _ => self.fold_chunks::<1, B>(start, len, init, f),
        }
    }

    #[inline]
    fn fold_chunks<const N: usize, B>(
        &self,
        mut start: u64,
        len: usize,
        mut acc: B,
        mut f: impl FnMut(B, u64) -> B,
    ) -> B {
        let mask = (1u64 << self.width) - 1;
        for _ in 0..len / N {
            let mut chunk = self
                .data
                .get(start * u64::from(self.width), self.width * N as u32);
            for _ in 0..N {
                acc = f(acc, chunk & mask);
                chunk >>= self.width;
            }
            start += N as u64;
        }
        for i in 0..len % N {
            acc = f(acc, self.get(start + i as u64));
        }
        acc
    }

    /// The bytes the array holds.
    pub(super) fn heap_size(&self) -> usize {
        self.data.heap_size()
    }

    /// The width of a value, in bits.
    pub(super) fn width(&self) -> u32 {
        self.width
    }

    /// A mutable copy of the array.
    pub(super) fn copy_mut(&self) -> PackedMut {
        PackedMut {
            data: self.data.copy_mut(),
            width: self.width,
        }
    }
}

/// An array of values of `width` bits being built, all 0 to start with.
pub(super) struct PackedMut {
    data: PackedArrayMut,
    width: u32,
}

impl PackedMut {
    /// `len` zeros of `width` bits (at most 64).
    pub(super) fn new(len: u64, width: u32) -> PackedMut {
        PackedMut {
            data: PackedArrayMut::new(len * u64::from(width)),
            width,
        }
    }

    /// The array of `values`, each as wide as the largest needs.
    pub(super) fn of(values: &[u32]) -> Packed {
        let max = values.iter().copied().max().unwrap_or(0);
        let width = bits_for(u64::from(max));
        Packed {
            data: PackedArray::from_values(values.iter().map(|&v| u64::from(v)), width),
            width,
        }
    }

    /// Value `i`, which is below the array's length.
    #[inline]
    pub(super) fn get(&self, i: u64) -> u64 {
        self.data.get(i * u64::from(self.width), self.width)
    }

    /// Sets value `i`, which is below the array's length, to the low
    /// `width` bits of `v`.
    #[inline]
    pub(super) fn set(&mut self, i: u64, v: u64) {
        self.data.set(i * u64::from(self.width), self.width, v);
    }

    /// The array, now immutable.
    pub(super) fn freeze(self) -> Packed {
        Packed {
            data: self.data.freeze(),
            width: self.width,
        }
    }
}

#[test]
fn folding_ordinal_ranges_matches_single_reads() {
    for width in 0..=32 {
        let mut values = PackedMut::new(71, width);
        for i in 0..71 {
            values.set(i, (i * 2654435761) & ((1u64 << width) - 1));
        }
        let values = values.freeze();
        for start in 0..=71 {
            for len in 0..=71 - start {
                let mut i = start;
                let n = values.fold_ordinals(start, len as usize, 0, |count, value| {
                    assert_eq!(value, values.get(i));
                    i += 1;
                    count + 1
                });
                assert_eq!(n, len);
            }
        }
    }
}
