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
