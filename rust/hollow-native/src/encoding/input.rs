// SPDX-License-Identifier: Apache-2.0

use std::io::{self, Read};

use super::{mutf8, varint};
use crate::blob::DecodeError;

/// The most memory a decoder allocates ahead of the data for a length read
/// from a blob. A longer section's memory grows as its bytes arrive, so a
/// corrupt length makes a truncated blob fail at its end rather than
/// exhaust memory first.
pub(crate) const EAGER_ALLOC_LIMIT: usize = 64 << 20;

/// The size of the read buffer.
const BUFFER_SIZE: usize = 64 << 10;

/// The buffered reader of blob data that every decoder of the crate reads
/// through (Java's `HollowBlobInput` over a stream).
///
/// A blob is decoded by one `BlobInput` from start to end: the header, then
/// every type state. Decoders take `&mut BlobInput<R>` rather than a reader
/// of their own, because a `BlobInput` reads ahead into its buffer, and the
/// bytes it has read ahead belong to whatever is decoded next.
///
/// The data is untrusted. Every method returns
/// [`DecodeError::UnexpectedEof`] if the data ends early, and allocates no
/// more than [`EAGER_ALLOC_LIMIT`] bytes for a length it has been given
/// before the data of that length has arrived.
pub(crate) struct BlobInput<R> {
    inner: R,
    /// Read-ahead buffer; `buf[pos..end]` is not consumed yet.
    buf: Box<[u8]>,
    pos: usize,
    end: usize,
}

impl<R: Read> BlobInput<R> {
    /// A reader of the blob `inner` holds, with a 64 KiB buffer.
    pub(crate) fn new(inner: R) -> Self {
        Self::with_buffer_size(inner, BUFFER_SIZE)
    }

    /// A reader with a buffer of `size` bytes (at least 16), for tests that
    /// exercise refills.
    pub(crate) fn with_buffer_size(inner: R, size: usize) -> Self {
        BlobInput {
            inner,
            buf: vec![0; size.max(16)].into_boxed_slice(),
            pos: 0,
            end: 0,
        }
    }

    fn buffered(&self) -> usize {
        self.end - self.pos
    }

    /// Moves the unconsumed bytes to the front of the buffer and reads more
    /// after them. Returns false at the end of the input. The buffer must not
    /// be full of unconsumed bytes.
    fn fill_more(&mut self) -> Result<bool, DecodeError> {
        if self.pos > 0 {
            self.buf.copy_within(self.pos..self.end, 0);
            self.end -= self.pos;
            self.pos = 0;
        }
        let space = &mut self.buf[self.end..];
        let capacity = space.len();
        loop {
            match self.inner.read(space) {
                Ok(0) => return Ok(false),
                Ok(n) if n <= capacity => {
                    self.end += n;
                    return Ok(true);
                }
                Ok(_) => {
                    return Err(DecodeError::Io(io::Error::other(
                        "reader returned more bytes than it was asked for",
                    )));
                }
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                Err(err) => return Err(err.into()),
            }
        }
    }

    /// Makes `n` bytes, at most the buffer's size, available in the buffer
    /// and returns them without consuming them.
    fn peek(&mut self, n: usize) -> Result<&[u8], DecodeError> {
        debug_assert!(n <= self.buf.len());
        while self.buffered() < n {
            if !self.fill_more()? {
                return Err(DecodeError::UnexpectedEof);
            }
        }
        Ok(&self.buf[self.pos..self.pos + n])
    }

    fn read_array<const N: usize>(&mut self) -> Result<[u8; N], DecodeError> {
        let mut out = [0; N];
        out.copy_from_slice(self.peek(N)?);
        self.pos += N;
        Ok(out)
    }

    /// Reads one byte.
    pub(crate) fn read_u8(&mut self) -> Result<u8, DecodeError> {
        if let Some(&b) = self.buf[..self.end].get(self.pos) {
            self.pos += 1;
            return Ok(b);
        }
        let [b] = self.read_array()?;
        Ok(b)
    }

    /// Reads a big-endian `u16` (Java's `readUnsignedShort`).
    pub(crate) fn read_u16(&mut self) -> Result<u16, DecodeError> {
        self.read_array().map(u16::from_be_bytes)
    }

    /// Reads a big-endian `i16` (Java's `readShort`).
    pub(crate) fn read_i16(&mut self) -> Result<i16, DecodeError> {
        self.read_array().map(i16::from_be_bytes)
    }

    /// Reads a big-endian `i32` (Java's `readInt`).
    pub(crate) fn read_i32(&mut self) -> Result<i32, DecodeError> {
        self.read_array().map(i32::from_be_bytes)
    }

    /// Reads a big-endian `i64` (Java's `readLong`).
    pub(crate) fn read_i64(&mut self) -> Result<i64, DecodeError> {
        self.read_array().map(i64::from_be_bytes)
    }

    /// Reads a varint `int`. The null marker is an error: no blob structure
    /// holds a null where this is called.
    pub(crate) fn read_vint(&mut self) -> Result<i32, DecodeError> {
        varint::read_vint_with(|| self.read_u8())
    }

    /// Reads a varint `long`. The null marker is an error.
    pub(crate) fn read_vlong(&mut self) -> Result<i64, DecodeError> {
        varint::read_vlong_with(|| self.read_u8())
    }

    /// Reads a varint `int` that counts something and must not be negative;
    /// `negative` is the error's description if it is, as in `"negative
    /// schema count"`.
    pub(crate) fn read_count(&mut self, negative: &'static str) -> Result<usize, DecodeError> {
        let n = self.read_vint()?;
        usize::try_from(n).map_err(|_| DecodeError::Corrupt(negative))
    }

    /// Fills `out` with the next bytes.
    pub(crate) fn read_exact(&mut self, out: &mut [u8]) -> Result<(), DecodeError> {
        let from_buffer = out.len().min(self.buffered());
        let (head, rest) = out.split_at_mut(from_buffer);
        head.copy_from_slice(&self.buf[self.pos..self.pos + from_buffer]);
        self.pos += from_buffer;
        if rest.is_empty() {
            Ok(())
        } else if rest.len() < self.buf.len() {
            rest.copy_from_slice(self.peek(rest.len())?);
            self.pos += rest.len();
            Ok(())
        } else {
            // The buffer is empty; read a large request straight into place.
            Ok(self.inner.read_exact(rest)?)
        }
    }

    /// Reads the next `n` bytes into a new vector. Memory beyond
    /// [`EAGER_ALLOC_LIMIT`] is allocated only as the data arrives.
    pub(crate) fn read_bytes(&mut self, n: usize) -> Result<Vec<u8>, DecodeError> {
        let mut out = Vec::with_capacity(n.min(EAGER_ALLOC_LIMIT));
        let from_buffer = n.min(self.buffered());
        out.extend_from_slice(&self.buf[self.pos..self.pos + from_buffer]);
        self.pos += from_buffer;
        let rest = (n - from_buffer) as u64;
        if rest > 0 {
            // read_to_end grows the vector as data arrives.
            let read = self.inner.by_ref().take(rest).read_to_end(&mut out)?;
            if (read as u64) < rest {
                return Err(DecodeError::UnexpectedEof);
            }
        }
        Ok(out)
    }

    /// Discards the next `n` bytes.
    pub(crate) fn skip(&mut self, n: u64) -> Result<(), DecodeError> {
        let from_buffer = n.min(self.buffered() as u64);
        self.pos += from_buffer as usize;
        let rest = n - from_buffer;
        if rest > 0 {
            let skipped = io::copy(&mut self.inner.by_ref().take(rest), &mut io::sink())?;
            if skipped < rest {
                return Err(DecodeError::UnexpectedEof);
            }
        }
        Ok(())
    }

    /// Appends the next `n` big-endian 64-bit words to `out`. Memory beyond
    /// [`EAGER_ALLOC_LIMIT`] is allocated only as the data arrives.
    pub(crate) fn read_words(&mut self, n: usize, out: &mut Vec<u64>) -> Result<(), DecodeError> {
        out.reserve(n.min(EAGER_ALLOC_LIMIT / 8));
        let mut remaining = n;
        while remaining > 0 {
            if self.buffered() < 8 {
                self.peek(8)?;
            }
            let words = (self.buffered() / 8).min(remaining);
            let bytes = &self.buf[self.pos..self.pos + words * 8];
            out.extend(bytes.chunks_exact(8).map(|chunk| {
                let mut word = [0; 8];
                word.copy_from_slice(chunk);
                u64::from_be_bytes(word)
            }));
            self.pos += words * 8;
            remaining -= words;
        }
        Ok(())
    }

    /// Appends the next `n` big-endian 64-bit words to `out` as
    /// little-endian bytes, 8 per word. Memory beyond [`EAGER_ALLOC_LIMIT`]
    /// is allocated only as the data arrives.
    pub(crate) fn read_le_words(&mut self, n: usize, out: &mut Vec<u8>) -> Result<(), DecodeError> {
        out.reserve(n.saturating_mul(8).min(EAGER_ALLOC_LIMIT));
        let mut remaining = n;
        while remaining > 0 {
            if self.buffered() < 8 {
                self.peek(8)?;
            }
            let words = (self.buffered() / 8).min(remaining);
            let start = out.len();
            out.extend_from_slice(&self.buf[self.pos..self.pos + words * 8]);
            super::output::swap_words(&mut out[start..]);
            self.pos += words * 8;
            remaining -= words;
        }
        Ok(())
    }

    /// Reads a string in Java's modified UTF-8 with its `u16` length prefix
    /// (Java's `readUTF`).
    pub(crate) fn read_utf(&mut self) -> Result<String, DecodeError> {
        let len = usize::from(self.read_u16()?);
        let decoded = if len <= self.buf.len() {
            let bytes = self.peek(len)?;
            let decoded = mutf8::decode(bytes);
            self.pos += len;
            decoded
        } else {
            mutf8::decode(&self.read_bytes(len)?)
        };
        decoded.map_err(DecodeError::Corrupt)
    }

    /// Reports whether the input is at its end, reading ahead if needed.
    pub(crate) fn at_end(&mut self) -> Result<bool, DecodeError> {
        Ok(self.buffered() == 0 && !self.fill_more()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::Rng;

    /// A reader that hands out data in random small pieces and is
    /// interrupted now and then, as a socket or a decompressor may be.
    struct Trickle {
        data: Vec<u8>,
        pos: usize,
        rng: Rng,
    }

    impl Read for Trickle {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            if self.rng.one_in(5) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let n = (1 + self.rng.index(7))
                .min(out.len())
                .min(self.data.len() - self.pos);
            out[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
            self.pos += n;
            Ok(n)
        }
    }

    fn trickle(data: Vec<u8>, seed: u64) -> BlobInput<Trickle> {
        BlobInput::with_buffer_size(
            Trickle {
                data,
                pos: 0,
                rng: Rng::new(seed),
            },
            16,
        )
    }

    fn sample() -> Vec<u8> {
        let mut data = Vec::new();
        data.push(0xab);
        data.extend_from_slice(&0xfffeu16.to_be_bytes());
        data.extend_from_slice(&(-2i32).to_be_bytes());
        data.extend_from_slice(&i64::MIN.to_be_bytes());
        varint::push_vint(&mut data, -1);
        varint::push_vlong(&mut data, 1 << 40);
        data.extend((0..40u8).map(|b| b.wrapping_mul(37)));
        for w in [1u64, u64::MAX, 0x0102_0304_0506_0708] {
            data.extend_from_slice(&w.to_be_bytes());
        }
        mutf8::push_utf(&mut data, "héllo").expect("short");
        mutf8::push_utf(&mut data, &"x".repeat(40)).expect("short");
        data
    }

    fn read_sample<R: Read>(input: &mut BlobInput<R>) -> Result<(), DecodeError> {
        assert_eq!(input.read_u8()?, 0xab);
        assert_eq!(input.read_u16()?, 0xfffe);
        assert_eq!(input.read_i32()?, -2);
        assert_eq!(input.read_i64()?, i64::MIN);
        assert_eq!(input.read_vint()?, -1);
        assert_eq!(input.read_vlong()?, 1 << 40);
        let mut head = [0; 3];
        input.read_exact(&mut head)?;
        assert_eq!(head, [0, 37, 74]);
        input.skip(5)?;
        let bytes = input.read_bytes(32)?;
        assert_eq!(bytes[0], 8u8.wrapping_mul(37));
        let mut words = vec![7];
        input.read_words(2, &mut words)?;
        assert_eq!(words, [7, 1, u64::MAX]);
        let mut le = vec![9];
        input.read_le_words(1, &mut le)?;
        assert_eq!(le, [9, 8, 7, 6, 5, 4, 3, 2, 1]);
        assert_eq!(input.read_utf()?, "héllo");
        assert_eq!(input.read_utf()?, "x".repeat(40));
        assert!(input.at_end()?);
        Ok(())
    }

    #[test]
    fn reads_every_primitive_across_refills() {
        let data = sample();
        read_sample(&mut BlobInput::new(&data[..])).expect("whole buffer");
        for seed in 0..50 {
            read_sample(&mut trickle(data.clone(), seed)).expect("trickled");
        }
    }

    /// Every truncation is an error, never a panic.
    #[test]
    fn truncated_input_is_unexpected_eof() {
        let data = sample();
        for n in 0..data.len() {
            let err = read_sample(&mut trickle(data[..n].to_vec(), n as u64))
                .expect_err("truncated input must fail");
            assert!(
                matches!(err, DecodeError::UnexpectedEof),
                "prefix {n}: {err}"
            );
        }
    }

    /// A huge length from a corrupt blob fails at the end of the data
    /// without allocating the length first.
    #[test]
    fn huge_lengths_fail_at_end_of_data() {
        let data = [0u8; 100];
        let mut input = BlobInput::new(&data[..]);
        assert!(matches!(
            input.read_bytes(usize::MAX / 2),
            Err(DecodeError::UnexpectedEof)
        ));
        let mut input = BlobInput::new(&data[..]);
        let mut words = Vec::new();
        assert!(matches!(
            input.read_words(usize::MAX / 16, &mut words),
            Err(DecodeError::UnexpectedEof)
        ));
        let mut input = BlobInput::new(&data[..]);
        let mut bytes = Vec::new();
        assert!(matches!(
            input.read_le_words(usize::MAX / 16, &mut bytes),
            Err(DecodeError::UnexpectedEof)
        ));
        let mut input = BlobInput::new(&data[..]);
        assert!(matches!(
            input.skip(u64::MAX),
            Err(DecodeError::UnexpectedEof)
        ));
    }

    #[test]
    fn corrupt_values_are_reported() {
        let mut input = BlobInput::new(&[0x80][..]);
        assert!(matches!(input.read_vint(), Err(DecodeError::Corrupt(_))));
        let mut input = BlobInput::new(&[0x81; 6][..]);
        assert!(matches!(input.read_vint(), Err(DecodeError::Corrupt(_))));
        let mut input = BlobInput::new(&[0x8f, 0xff, 0xff, 0xff, 0x7f][..]);
        assert!(matches!(
            input.read_count("negative count"),
            Err(DecodeError::Corrupt("negative count"))
        ));
        let mut input = BlobInput::new(&[0x00, 0x01, 0xff][..]);
        assert!(matches!(input.read_utf(), Err(DecodeError::Corrupt(_))));
    }

    #[test]
    fn io_errors_are_passed_on() {
        struct Failing;
        impl Read for Failing {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::new(io::ErrorKind::PermissionDenied, "no"))
            }
        }
        let mut input = BlobInput::new(Failing);
        match input.read_u8() {
            Err(DecodeError::Io(err)) => assert_eq!(err.kind(), io::ErrorKind::PermissionDenied),
            other => panic!("unexpected {other:?}"),
        }
    }
}
