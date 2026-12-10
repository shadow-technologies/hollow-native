// SPDX-License-Identifier: Apache-2.0

//! The hash functions whose values are visible in blobs, bit for bit as Java
//! computes them (Java's `com.netflix.hollow.core.memory.encoding.HashCodes`),
//! and Java's `String.hashCode`.
//!
//! Set and map records are hash tables whose bucket positions are derived
//! from these hashes, so a writer must compute exactly what Java computes or
//! a Java consumer will not find the elements it looks up.

use super::varint;

/// The seed of Hollow's MurmurHash3 (Java's `HashCodes.MURMURHASH_SEED`).
const MURMUR_SEED: u32 = 0xeab5_24b9;

/// The largest number of elements a set or map record may hold (Java's
/// `HollowConstants.HASH_TABLE_MAX_SIZE`): 70% of 2^30 buckets.
pub(crate) const HASH_TABLE_MAX_ELEMENTS: usize = ((1u64 << 30) * 7 / 10) as usize;

/// MurmurHash3 x86 32-bit of `data` with Hollow's seed (Java's
/// `HashCodes.hashCode(byte[])`).
pub(crate) fn hash_bytes(data: &[u8]) -> i32 {
    murmur3_32(data, MURMUR_SEED) as i32
}

/// MurmurHash3 x86 32-bit, as Java's `HashCodes.hashCode(ByteData, long,
/// int)` computes it for any seed.
fn murmur3_32(data: &[u8], seed: u32) -> u32 {
    const C1: u32 = 0xcc9e_2d51;
    const C2: u32 = 0x1b87_3593;
    let mix = |k: u32| k.wrapping_mul(C1).rotate_left(15).wrapping_mul(C2);

    let mut h = seed;
    let mut blocks = data.chunks_exact(4);
    for block in &mut blocks {
        let k = u32::from_le_bytes([block[0], block[1], block[2], block[3]]);
        h ^= mix(k);
        h = h.rotate_left(13).wrapping_mul(5).wrapping_add(0xe654_6b64);
    }
    let tail = blocks.remainder();
    if !tail.is_empty() {
        let k = tail
            .iter()
            .rev()
            .fold(0u32, |k, &b| (k << 8) | u32::from(b));
        h ^= mix(k);
    }

    // Java hashes an int length; data longer than that is never hashed.
    h ^= data.len() as u32;
    h ^= h >> 16;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^= h >> 16;
    h
}

/// The hash of a string as Hollow stores strings (Java's
/// `HashCodes.hashCode(String)`): MurmurHash3 of its UTF-16 code units, each
/// written as a varint. An ASCII string hashes like its bytes.
pub(crate) fn hash_string(s: &str) -> i32 {
    let mut bytes = Vec::with_capacity(s.len());
    for unit in s.encode_utf16() {
        varint::push_vint(&mut bytes, i32::from(unit));
    }
    hash_bytes(&bytes)
}

/// Hollow's mix of an `int` (Java's `HashCodes.hashInt`), used for int
/// fields and ordinals.
pub(crate) fn hash_int(key: i32) -> i32 {
    let mut k = key as u32;
    k = (!k).wrapping_add(k << 15);
    k ^= k >> 12;
    k = k.wrapping_add(k << 2);
    k ^= k >> 4;
    k = k.wrapping_mul(2057);
    k ^= k >> 16;
    k as i32
}

/// Hollow's mix of a `long` (Java's `HashCodes.hashLong`), truncated to an
/// `int` as Java truncates it.
pub(crate) fn hash_long(key: i64) -> i32 {
    let mut k = key as u64;
    k = (!k).wrapping_add(k << 18);
    k ^= k >> 31;
    k = k.wrapping_mul(21);
    k ^= k >> 11;
    k = k.wrapping_add(k << 6);
    k ^= k >> 22;
    k as i32
}

/// The number of buckets of the hash table of a set or map record holding
/// `elements` elements (Java's `HashCodes.hashTableSize`): a power of two at
/// a load factor of at most 70%, with 1 bucket for no elements and 2 per
/// element below 3. `None` if `elements` exceeds
/// [`HASH_TABLE_MAX_ELEMENTS`], where Java throws.
pub(crate) fn hash_table_size(elements: usize) -> Option<usize> {
    match elements {
        0 => Some(1),
        1 | 2 => Some(elements * 2),
        n if n > HASH_TABLE_MAX_ELEMENTS => None,
        n => {
            // n * 10 fits: n is below 2^30.
            let after_load_factor = n * 10 / 7;
            // Java's 1 << (32 - numberOfLeadingZeros(x - 1)) for x >= 4.
            Some(after_load_factor.next_power_of_two())
        }
    }
}

/// Java's `String.hashCode` of `s`: `s[0]*31^(n-1) + ... + s[n-1]` over its
/// UTF-16 code units, wrapping. A character outside the Basic Multilingual
/// Plane counts as its two surrogate units, as in Java.
pub(crate) fn java_string_hash(s: &str) -> i32 {
    s.encode_utf16().fold(0i32, |h, unit| {
        h.wrapping_mul(31).wrapping_add(i32::from(unit))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Values computed by Java's HashCodes (go/testdata/java-fixtures/hashes.txt).
    #[test]
    fn hashes_match_java() {
        assert_eq!(hash_bytes(b"Movie"), 1_703_479_209);
        assert_eq!(hash_string("Movie"), 1_703_479_209);
        assert_eq!(hash_string("é"), 1_162_466_540);
        assert_eq!(hash_int(12345), 1_521_615_624);
        assert_eq!(hash_long(1_234_567_890_123), -1_187_240_199);
    }

    /// Published MurmurHash3 x86-32 vectors, which cover every tail length
    /// and the sign handling of bytes above 0x7f.
    #[test]
    fn murmur_matches_reference_vectors() {
        let cases: &[(&[u8], u32, u32)] = &[
            (b"", 0, 0),
            (b"", 1, 0x514e_28b7),
            (b"", 0xffff_ffff, 0x81f1_6f39),
            (b"\xff\xff\xff\xff", 0, 0x7629_3b50),
            (b"!Ce\x87", 0, 0xf55b_516b),
            (b"!Ce\x87", 0x5082_edee, 0x2362_f9de),
            (b"!Ce", 0, 0x7e4a_8634),
            (b"!C", 0, 0xa0f7_b07a),
            (b"!", 0, 0x7266_1cf4),
            (b"\0\0\0\0", 0, 0x2362_f9de),
            (b"aaaa", 0x9747_b28c, 0x5a97_808a),
            (b"Hello, world!", 0x9747_b28c, 0x2488_4cba),
        ];
        for &(data, seed, want) in cases {
            assert_eq!(murmur3_32(data, seed), want, "{data:?} seed {seed:#x}");
        }
    }

    #[test]
    fn hash_table_size_matches_java() {
        let cases = [
            (0, 1),
            (1, 2),
            (2, 4),
            (3, 4),
            (4, 8),
            (7, 16),
            (100, 256),
            (716, 1024),
            (717, 1024),
            (718, 2048),
            (HASH_TABLE_MAX_ELEMENTS, 1 << 30),
        ];
        for (elements, buckets) in cases {
            assert_eq!(
                hash_table_size(elements),
                Some(buckets),
                "{elements} elements"
            );
        }
        assert_eq!(hash_table_size(HASH_TABLE_MAX_ELEMENTS + 1), None);
        assert_eq!(hash_table_size(usize::MAX), None);
    }

    #[test]
    fn java_string_hash_counts_utf16_units() {
        assert_eq!(java_string_hash(""), 0);
        assert_eq!(java_string_hash("a"), 97);
        // "Movie".hashCode() in Java.
        assert_eq!(java_string_hash("Movie"), 74_534_672);
        assert_eq!(java_string_hash("é"), 0xe9);
        // U+1F600 is the surrogate pair D83D DE00: 0xD83D * 31 + 0xDE00.
        assert_eq!(java_string_hash("😀"), 0xd83d * 31 + 0xde00);
        // Wraps like Java's int arithmetic.
        assert_eq!(java_string_hash("polygenelubricants"), i32::MIN);
    }
}
