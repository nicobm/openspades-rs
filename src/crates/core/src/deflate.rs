//! Port of `Sources/Core/DeflateStream.*` (zlib).
//!
//! The C++ class wraps zlib's `deflate`/`inflate`. Here `flate2`'s pure-Rust
//! backend provides the same zlib stream; compression level 5 matches the
//! original.

use std::io::{Read, Write};

use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;

use crate::error::{CoreError, CoreResult};
use crate::stream::Stream;

pub struct DeflateReader<R: Read> {
    inner: ZlibDecoder<R>,
}

impl<R: Read> DeflateReader<R> {
    pub fn new(inner: R) -> Self {
        Self {
            inner: ZlibDecoder::new(inner),
        }
    }

    pub fn into_inner(self) -> R {
        self.inner.into_inner()
    }
}

impl<R: Read + Send> Stream for DeflateReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> CoreResult<usize> {
        self.inner.read(buf).map_err(CoreError::from)
    }
}

pub struct DeflateWriter<W: Write> {
    inner: Option<ZlibEncoder<W>>,
}

impl<W: Write> DeflateWriter<W> {
    pub fn new(inner: W) -> Self {
        Self {
            inner: Some(ZlibEncoder::new(inner, Compression::new(5))),
        }
    }

    pub fn finish(mut self) -> CoreResult<W> {
        self.inner
            .take()
            .ok_or_else(|| CoreError::new("RuntimeError", "DeflateStream is already finished"))?
            .finish()
            .map_err(CoreError::from)
    }
}

impl<W: Write + Send> Stream for DeflateWriter<W> {
    fn read(&mut self, _buf: &mut [u8]) -> CoreResult<usize> {
        Err(CoreError::new("RuntimeError", "Unsupported"))
    }

    fn write(&mut self, buf: &[u8]) -> CoreResult<()> {
        self.inner
            .as_mut()
            .ok_or_else(|| CoreError::new("RuntimeError", "DeflateStream is already finished"))?
            .write_all(buf)
            .map_err(CoreError::from)
    }

    fn write_byte(&mut self, byte: u8) -> CoreResult<()> {
        self.write(&[byte])
    }

    fn flush(&mut self) -> CoreResult<()> {
        self.inner
            .as_mut()
            .ok_or_else(|| CoreError::new("RuntimeError", "DeflateStream is already finished"))?
            .flush()
            .map_err(CoreError::from)
    }
}

/// Convenience: compress an in-memory buffer with the default level.
pub fn compress(data: &[u8]) -> CoreResult<Vec<u8>> {
    let mut writer = DeflateWriter::new(Vec::new());
    writer.write(data)?;
    writer.finish()
}

/// Convenience: decompress an in-memory zlib stream.
pub fn decompress(data: &[u8]) -> CoreResult<Vec<u8>> {
    let mut reader = DeflateReader::new(data);
    reader.read_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zlib_roundtrip() {
        let data = b"OpenSpades zlib roundtrip: 0123456789".repeat(20);
        let compressed = compress(&data).unwrap();
        assert!(!compressed.is_empty());
        assert_ne!(compressed, data);
        let restored = decompress(&compressed).unwrap();
        assert_eq!(restored, data);
    }

    #[test]
    fn truncated_stream_errors() {
        let data = compress(b"hello").unwrap();
        assert!(decompress(&data[..data.len() / 2]).is_err());
    }

    #[test]
    fn writer_flush_does_not_finish() {
        let mut writer = DeflateWriter::new(Vec::new());
        writer.write(b"abc").unwrap();
        writer.flush().unwrap();
        let out = writer.finish().unwrap();
        assert_eq!(decompress(&out).unwrap(), b"abc");
    }
}
