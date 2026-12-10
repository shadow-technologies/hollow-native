// SPDX-License-Identifier: Apache-2.0

use std::io::{self, Write};

use super::{mutf8, varint};

/// The size at which the buffer is written out.
const BUFFER_SIZE: usize = 64 << 10;

/// The buffered writer every encoder of blob data writes through (Java's
/// `DataOutputStream` with Hollow's `VarInt`).
///
/// Data is collected in a buffer and written to the inner writer in large
/// pieces. [`finish`](Self::finish) writes what is left and must be called
/// at the end: dropping a `BlobOutput` discards its buffer.
pub(crate) struct BlobOutput<W: Write> {
    inner: W,
    buf: Vec<u8>,
}

impl<W: Write> BlobOutput<W> {
    /// A writer to `inner`.
    pub(crate) fn new(inner: W) -> Self {
        BlobOutput {
            inner,
            buf: Vec::new(),
        }
    }

    /// Writes the buffer out once it is full.
    fn spill(&mut self) -> io::Result<()> {
        if self.buf.len() >= BUFFER_SIZE {
            self.inner.write_all(&self.buf)?;
            self.buf.clear();
        }
        Ok(())
    }

    /// Writes one byte.
    pub(crate) fn write_u8(&mut self, value: u8) -> io::Result<()> {
        self.buf.push(value);
        self.spill()
    }

    /// Writes a big-endian `u16` (Java's `writeShort`).
    pub(crate) fn write_u16(&mut self, value: u16) -> io::Result<()> {
        self.write_bytes(&value.to_be_bytes())
    }

    /// Writes a big-endian `i32` (Java's `writeInt`).
    pub(crate) fn write_i32(&mut self, value: i32) -> io::Result<()> {
        self.write_bytes(&value.to_be_bytes())
    }

    /// Writes a big-endian `i64` (Java's `writeLong`).
    pub(crate) fn write_i64(&mut self, value: i64) -> io::Result<()> {
        self.write_bytes(&value.to_be_bytes())
    }

    /// Writes a varint `int`.
    pub(crate) fn write_vint(&mut self, value: i32) -> io::Result<()> {
        varint::push_vint(&mut self.buf, value);
        self.spill()
    }

    /// Writes a varint `long`.
    pub(crate) fn write_vlong(&mut self, value: i64) -> io::Result<()> {
        varint::push_vlong(&mut self.buf, value);
        self.spill()
    }

    /// Writes bytes as they are.
    pub(crate) fn write_bytes(&mut self, bytes: &[u8]) -> io::Result<()> {
        if bytes.len() >= BUFFER_SIZE {
            self.inner.write_all(&self.buf)?;
            self.buf.clear();
            return self.inner.write_all(bytes);
        }
        self.buf.extend_from_slice(bytes);
        self.spill()
    }

    /// Writes 64-bit words, each big-endian.
    pub(crate) fn write_words(&mut self, words: &[u64]) -> io::Result<()> {
        for chunk in words.chunks(BUFFER_SIZE / 8) {
            self.buf.reserve(chunk.len() * 8);
            for word in chunk {
                self.buf.extend_from_slice(&word.to_be_bytes());
            }
            self.spill()?;
        }
        Ok(())
    }

    /// Writes 64-bit words held as little-endian bytes (a multiple of 8),
    /// each big-endian.
    pub(crate) fn write_le_words(&mut self, bytes: &[u8]) -> io::Result<()> {
        debug_assert!(bytes.len() % 8 == 0);
        for chunk in bytes.chunks(BUFFER_SIZE) {
            let start = self.buf.len();
            self.buf.extend_from_slice(chunk);
            swap_words(&mut self.buf[start..]);
            self.spill()?;
        }
        Ok(())
    }

    /// Writes a string in Java's modified UTF-8 with its `u16` length prefix
    /// (Java's `writeUTF`). A string longer than Java can write is an error
    /// of kind [`InvalidInput`](io::ErrorKind::InvalidInput), and nothing is
    /// written.
    pub(crate) fn write_utf(&mut self, s: &str) -> io::Result<()> {
        mutf8::push_utf(&mut self.buf, s)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidInput, err))?;
        self.spill()
    }

    /// Writes what is buffered, flushes the inner writer and returns it.
    pub(crate) fn finish(mut self) -> io::Result<W> {
        self.inner.write_all(&self.buf)?;
        self.inner.flush()?;
        Ok(self.inner)
    }
}

/// Reverses the bytes of every 8-byte word of `bytes` (a multiple of 8),
/// turning big-endian words into little-endian ones and back.
pub(crate) fn swap_words(bytes: &mut [u8]) {
    for chunk in bytes.chunks_exact_mut(8) {
        let mut word = [0; 8];
        word.copy_from_slice(chunk);
        chunk.copy_from_slice(&u64::from_be_bytes(word).to_le_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoding::BlobInput;

    #[test]
    fn writes_what_blob_input_reads() {
        let mut out = BlobOutput::new(Vec::new());
        out.write_u8(7).unwrap();
        out.write_u16(0xbeef).unwrap();
        out.write_i32(-5).unwrap();
        out.write_i64(1 << 50).unwrap();
        out.write_vint(300).unwrap();
        out.write_vlong(-1).unwrap();
        out.write_utf("Movie").unwrap();
        let words: Vec<u64> = (0..20_000u64)
            .map(|i| i.wrapping_mul(0x9e37_79b9_7f4a_7c15))
            .collect();
        out.write_words(&words).unwrap();
        let le: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        out.write_le_words(&le).unwrap();
        out.write_bytes(&vec![0x5a; 70_000]).unwrap();
        let bytes = out.finish().unwrap();

        let mut input = BlobInput::new(&bytes[..]);
        assert_eq!(input.read_u8().unwrap(), 7);
        assert_eq!(input.read_u16().unwrap(), 0xbeef);
        assert_eq!(input.read_i32().unwrap(), -5);
        assert_eq!(input.read_i64().unwrap(), 1 << 50);
        assert_eq!(input.read_vint().unwrap(), 300);
        assert_eq!(input.read_vlong().unwrap(), -1);
        assert_eq!(input.read_utf().unwrap(), "Movie");
        let mut read = Vec::new();
        input.read_words(words.len(), &mut read).unwrap();
        assert_eq!(read, words);
        let mut read_le = Vec::new();
        input.read_le_words(words.len(), &mut read_le).unwrap();
        assert_eq!(read_le, le);
        assert_eq!(input.read_bytes(70_000).unwrap(), vec![0x5a; 70_000]);
        assert!(input.at_end().unwrap());
    }

    #[test]
    fn refuses_strings_java_cannot_write() {
        let mut out = BlobOutput::new(Vec::new());
        let err = out.write_utf(&"a".repeat(70_000)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        assert!(out.finish().unwrap().is_empty());
    }
}
