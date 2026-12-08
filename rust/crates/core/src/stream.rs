//! Port of `Sources/Core/IStream.h` and the memory/file stream
//! implementations.
//!
//! The original API uses `size_t` return values and `-1` for EOF. This port
//! uses `CoreResult` and `Option<u8>` so callers must handle I/O errors, while
//! keeping the same observable behavior for valid input.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::error::{CoreError, CoreResult};

fn raise(message: impl Into<String>) -> CoreError {
    CoreError::new("RuntimeError", message)
}

fn unsupported() -> CoreError {
    CoreError::new("RuntimeError", "Unsupported")
}

/// A readable/writable byte stream.
pub trait Stream: Send {
    /// Reads one byte; `None` means end of stream.
    fn read_byte(&mut self) -> CoreResult<Option<u8>> {
        let mut b = [0u8; 1];
        if self.read(&mut b)? == 0 {
            Ok(None)
        } else {
            Ok(Some(b[0]))
        }
    }

    /// Reads up to `buf.len()` bytes and returns how many were read.
    fn read(&mut self, buf: &mut [u8]) -> CoreResult<usize>;

    /// Writes one byte. Streams that are read-only return an error.
    fn write_byte(&mut self, _byte: u8) -> CoreResult<()> {
        Err(unsupported())
    }

    fn write(&mut self, buf: &[u8]) -> CoreResult<()> {
        for &b in buf {
            self.write_byte(b)?;
        }
        Ok(())
    }

    fn position(&mut self) -> CoreResult<u64> {
        Err(unsupported())
    }

    fn set_position(&mut self, _pos: u64) -> CoreResult<()> {
        Err(unsupported())
    }

    fn length(&self) -> CoreResult<u64> {
        Err(unsupported())
    }

    fn set_length(&mut self, _len: u64) -> CoreResult<()> {
        Err(unsupported())
    }

    fn flush(&mut self) -> CoreResult<()> {
        Ok(())
    }

    /// Port of `Read(size_t maxBytes)` returning raw bytes.
    fn read_bytes(&mut self, max_bytes: usize) -> CoreResult<Vec<u8>> {
        let mut out = Vec::new();
        let mut remaining = max_bytes;
        let mut chunk = [0u8; 2048];
        while remaining > 0 {
            let want = remaining.min(chunk.len());
            let n = self.read(&mut chunk[..want])?;
            if n == 0 {
                break;
            }
            out.extend_from_slice(&chunk[..n]);
            remaining -= n;
        }
        Ok(out)
    }

    /// Port of `ReadAllBytes`.
    fn read_all(&mut self) -> CoreResult<Vec<u8>> {
        self.read_bytes(0x7fff_ffff)
    }

    fn read_little_short(&mut self) -> CoreResult<u16> {
        let mut b = [0u8; 2];
        if self.read(&mut b)? != 2 {
            return Err(raise("Unexpected end of stream"));
        }
        Ok(u16::from_le_bytes(b))
    }

    fn read_little_int(&mut self) -> CoreResult<u32> {
        let mut b = [0u8; 4];
        if self.read(&mut b)? != 4 {
            return Err(raise("Unexpected end of stream"));
        }
        Ok(u32::from_le_bytes(b))
    }
}

/// Port of `MemoryStream`: a fixed-size buffer view with a read-only or
/// writable flag.
#[derive(Debug, Clone)]
pub struct MemoryStream {
    data: Vec<u8>,
    position: u64,
    can_write: bool,
}

impl MemoryStream {
    /// Owns `data`; reads and (when `can_write`) writes are allowed.
    pub fn new(data: Vec<u8>, can_write: bool) -> Self {
        Self {
            data,
            position: 0,
            can_write,
        }
    }

    /// Read-only view over a byte slice.
    pub fn from_slice(data: &[u8]) -> Self {
        Self::new(data.to_vec(), false)
    }

    /// Creates a writable buffer of `len` zeroed bytes.
    pub fn writable_buffer(len: usize) -> Self {
        Self::new(vec![0u8; len], true)
    }

    pub fn into_data(self) -> Vec<u8> {
        self.data
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.data
    }
}

impl Stream for MemoryStream {
    fn read(&mut self, buf: &mut [u8]) -> CoreResult<usize> {
        if self.position >= self.data.len() as u64 {
            return Ok(0);
        }
        let max_bytes = self.data.len() as u64 - self.position;
        let n = (buf.len() as u64).min(max_bytes) as usize;
        buf[..n].copy_from_slice(&self.data[self.position as usize..self.position as usize + n]);
        self.position += n as u64;
        Ok(n)
    }

    fn write_byte(&mut self, byte: u8) -> CoreResult<()> {
        // NOTE: the original `MemoryStream::WriteByte` has the `canWrite`
        // check inverted (it rejects writable streams and writes into
        // read-only ones). That is undefined behavior in C++; the port keeps
        // the intended behavior instead.
        if !self.can_write {
            return Err(raise("Write prohibited"));
        }
        if self.position >= self.data.len() as u64 {
            return Err(raise(
                "Attempted to write beyond the specified memory range.",
            ));
        }
        self.data[self.position as usize] = byte;
        self.position += 1;
        Ok(())
    }

    fn write(&mut self, buf: &[u8]) -> CoreResult<()> {
        if !self.can_write {
            return Err(raise("Write prohibited"));
        }
        let end = self.position.checked_add(buf.len() as u64);
        match end {
            Some(end) if end <= self.data.len() as u64 => {
                self.data[self.position as usize..end as usize].copy_from_slice(buf);
                self.position = end;
                Ok(())
            }
            _ => Err(raise(
                "Attempted to write beyond the specified memory range.",
            )),
        }
    }

    fn position(&mut self) -> CoreResult<u64> {
        Ok(self.position)
    }

    fn set_position(&mut self, pos: u64) -> CoreResult<()> {
        self.position = pos;
        Ok(())
    }

    fn length(&self) -> CoreResult<u64> {
        Ok(self.data.len() as u64)
    }

    fn set_length(&mut self, _len: u64) -> CoreResult<()> {
        Err(raise("Changing the length of MemroyStream is prohibited."))
    }
}

/// Port of `DynamicMemoryStream`: a growable in-memory stream.
#[derive(Debug, Default, Clone)]
pub struct DynamicMemoryStream {
    data: Vec<u8>,
    position: u64,
}

impl DynamicMemoryStream {
    pub fn new() -> Self {
        Self {
            data: Vec::new(),
            position: 0,
        }
    }

    pub fn into_data(self) -> Vec<u8> {
        self.data
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.data
    }
}

impl Stream for DynamicMemoryStream {
    fn read(&mut self, buf: &mut [u8]) -> CoreResult<usize> {
        if self.position >= self.data.len() as u64 {
            return Ok(0);
        }
        let max_bytes = self.data.len() as u64 - self.position;
        let n = (buf.len() as u64).min(max_bytes) as usize;
        buf[..n].copy_from_slice(&self.data[self.position as usize..self.position as usize + n]);
        self.position += n as u64;
        Ok(n)
    }

    fn write_byte(&mut self, byte: u8) -> CoreResult<()> {
        let pos = self.position as usize;
        if pos >= self.data.len() {
            self.data.resize(pos + 1, 0);
        }
        self.data[pos] = byte;
        self.position += 1;
        Ok(())
    }

    fn write(&mut self, buf: &[u8]) -> CoreResult<()> {
        let pos = self.position as usize;
        let end = pos
            .checked_add(buf.len())
            .ok_or_else(|| raise("Memory block size exceeded"))?;
        if end > self.data.len() {
            self.data.resize(end, 0);
        }
        self.data[pos..end].copy_from_slice(buf);
        self.position = end as u64;
        Ok(())
    }

    fn position(&mut self) -> CoreResult<u64> {
        Ok(self.position)
    }

    fn set_position(&mut self, pos: u64) -> CoreResult<()> {
        self.position = pos;
        Ok(())
    }

    fn length(&self) -> CoreResult<u64> {
        Ok(self.data.len() as u64)
    }

    fn set_length(&mut self, len: u64) -> CoreResult<()> {
        let len = usize::try_from(len).map_err(|_| raise("Memory block size exceeded"))?;
        self.data.resize(len, 0);
        Ok(())
    }
}

/// Port of `SdlFileStream`: a file-backed seekable stream.
#[derive(Debug)]
pub struct FileStream {
    file: File,
    path: PathBuf,
}

impl FileStream {
    pub fn open_read(path: impl AsRef<Path>) -> CoreResult<Self> {
        let path = path.as_ref().to_path_buf();
        let file = File::open(&path).map_err(|e| {
            raise(format!(
                "I/O error while opening {} for reading: {e}",
                path.display()
            ))
        })?;
        Ok(Self { file, path })
    }

    pub fn open_write(path: impl AsRef<Path>) -> CoreResult<Self> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    raise(format!(
                        "I/O error while creating a directory for {}: {e}",
                        path.display()
                    ))
                })?;
            }
        }
        let file = File::create(&path).map_err(|e| {
            raise(format!(
                "I/O error while opening {} for writing: {e}",
                path.display()
            ))
        })?;
        Ok(Self { file, path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Stream for FileStream {
    fn read(&mut self, buf: &mut [u8]) -> CoreResult<usize> {
        self.file.read(buf).map_err(CoreError::from)
    }

    fn write_byte(&mut self, byte: u8) -> CoreResult<()> {
        self.file.write_all(&[byte]).map_err(CoreError::from)
    }

    fn write(&mut self, buf: &[u8]) -> CoreResult<()> {
        self.file.write_all(buf).map_err(CoreError::from)
    }

    fn position(&mut self) -> CoreResult<u64> {
        self.file.stream_position().map_err(CoreError::from)
    }

    fn set_position(&mut self, pos: u64) -> CoreResult<()> {
        self.file
            .seek(SeekFrom::Start(pos))
            .map(|_| ())
            .map_err(CoreError::from)
    }

    fn length(&self) -> CoreResult<u64> {
        Ok(self.file.metadata().map_err(CoreError::from)?.len())
    }

    fn set_length(&mut self, len: u64) -> CoreResult<()> {
        self.file.set_len(len).map_err(CoreError::from)
    }

    fn flush(&mut self) -> CoreResult<()> {
        self.file.flush().map_err(CoreError::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_all(stream: &mut dyn Stream) -> Vec<u8> {
        stream.read_all().unwrap()
    }

    #[test]
    fn memory_stream_reads_and_seeks() {
        let mut s = MemoryStream::from_slice(b"hello world");
        let mut buf = [0u8; 5];
        assert_eq!(s.read(&mut buf).unwrap(), 5);
        assert_eq!(&buf, b"hello");
        assert_eq!(s.position().unwrap(), 5);
        s.set_position(6).unwrap();
        assert_eq!(s.read_bytes(100).unwrap(), b"world");
        assert_eq!(s.read_byte().unwrap(), None);
    }

    #[test]
    fn memory_stream_rejects_write_when_read_only() {
        let mut s = MemoryStream::from_slice(b"abc");
        assert!(s.write(b"x").is_err());
    }

    #[test]
    fn dynamic_stream_grows() {
        let mut s = DynamicMemoryStream::new();
        s.write(b"abc").unwrap();
        s.set_position(1).unwrap();
        s.write(b"XY").unwrap();
        assert_eq!(s.as_slice(), b"aXY");
        assert_eq!(s.length().unwrap(), 3);
        s.set_position(5).unwrap();
        s.write_byte(b'!').unwrap();
        assert_eq!(s.as_slice(), b"aXY\0\0!");
    }

    #[test]
    fn file_stream_roundtrip() {
        let path = std::env::temp_dir().join(format!(
            "osp-stream-{}-{}.bin",
            std::process::id(),
            crate::math::sample_random()
        ));
        {
            let mut s = FileStream::open_write(&path).unwrap();
            s.write(b"line\n").unwrap();
            s.flush().unwrap();
        }
        {
            let mut s = FileStream::open_read(&path).unwrap();
            assert_eq!(read_all(&mut s), b"line\n");
            assert_eq!(s.length().unwrap(), 5);
            s.set_position(2).unwrap();
            assert_eq!(s.read_bytes(2).unwrap(), b"ne");
        }
        let _ = std::fs::remove_file(path);
    }
}

// ---------------------------------------------------------------------------
// Pipe stream (port of the blocking pipe used by `GameMapLoader`)
// ---------------------------------------------------------------------------

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};

struct PipeInner {
    queue: VecDeque<u8>,
    closed: bool,
}

type PipeShared = Arc<(Mutex<PipeInner>, Condvar)>;

/// The writable half of a blocking pipe.
#[derive(Clone)]
pub struct PipeWriter {
    shared: PipeShared,
}

/// The readable half of a blocking pipe.
pub struct PipeReader {
    shared: PipeShared,
}

impl PipeWriter {
    /// Closes the pipe: the reader returns EOF after draining the queue.
    pub fn close(&mut self) {
        let (lock, cvar) = &*self.shared;
        let mut inner = lock.lock().unwrap();
        inner.closed = true;
        cvar.notify_all();
    }

    pub fn is_closed(&self) -> bool {
        let (lock, _) = &*self.shared;
        lock.lock().unwrap().closed
    }
}

impl Stream for PipeWriter {
    fn read(&mut self, _buf: &mut [u8]) -> CoreResult<usize> {
        Err(unsupported())
    }

    fn write(&mut self, buf: &[u8]) -> CoreResult<()> {
        let (lock, cvar) = &*self.shared;
        let mut inner = lock.lock().unwrap();
        if inner.closed {
            return Err(raise("The raw data channel is already closed."));
        }
        inner.queue.extend(buf.iter().copied());
        cvar.notify_all();
        Ok(())
    }

    fn write_byte(&mut self, byte: u8) -> CoreResult<()> {
        Stream::write(self, &[byte])
    }
}

impl Stream for PipeReader {
    fn read(&mut self, buf: &mut [u8]) -> CoreResult<usize> {
        let (lock, cvar) = &*self.shared;
        let mut inner = lock.lock().unwrap();
        loop {
            if !inner.queue.is_empty() {
                let n = buf.len().min(inner.queue.len());
                for slot in buf.iter_mut().take(n) {
                    *slot = inner.queue.pop_front().unwrap();
                }
                return Ok(n);
            }
            if inner.closed {
                return Ok(0);
            }
            inner = cvar.wait(inner).unwrap();
        }
    }

    fn write_byte(&mut self, _byte: u8) -> CoreResult<()> {
        Err(unsupported())
    }
}

/// Creates a connected blocking pipe.
pub fn create_pipe() -> (PipeWriter, PipeReader) {
    let shared = Arc::new((
        Mutex::new(PipeInner {
            queue: VecDeque::new(),
            closed: false,
        }),
        Condvar::new(),
    ));
    (
        PipeWriter {
            shared: shared.clone(),
        },
        PipeReader { shared },
    )
}

/// Adapts any blocking `Read` implementation to the `Stream` trait.
pub struct ReadStream<R: std::io::Read> {
    inner: R,
}

impl<R: std::io::Read> ReadStream<R> {
    pub fn new(inner: R) -> Self {
        Self { inner }
    }

    pub fn into_inner(self) -> R {
        self.inner
    }
}

impl<R: std::io::Read + Send> Stream for ReadStream<R> {
    fn read(&mut self, buf: &mut [u8]) -> CoreResult<usize> {
        self.inner.read(buf).map_err(CoreError::from)
    }
}

#[cfg(test)]
mod pipe_tests {
    use super::*;

    #[test]
    fn pipe_delivers_all_bytes_and_eof() {
        let (mut writer, mut reader) = create_pipe();
        let t = std::thread::spawn(move || {
            Stream::write(&mut writer, b"hello").unwrap();
            Stream::write(&mut writer, b" world").unwrap();
            writer.close();
        });
        assert_eq!(reader.read_all().unwrap(), b"hello world");
        t.join().unwrap();
    }

    #[test]
    fn write_after_close_fails() {
        let (mut writer, _reader) = create_pipe();
        writer.close();
        assert!(Stream::write(&mut writer, b"x").is_err());
    }
}

impl std::io::Read for PipeReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        Stream::read(self, buf)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))
    }
}

impl std::io::Write for PipeWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        Stream::write(self, buf)
            .map(|_| buf.len())
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
