//! Pure-Rust read-only ZIP archive filesystem (port of `ZipFileSystem.*`).
//!
//! Uses `flate2`'s pure-Rust backend for DEFLATE entries (method 8) and plain
//! slicing for STORE entries (method 0). Rejects path-traversal segments (`..`)
//! and enforces read-only access.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;

use flate2::read::DeflateDecoder;

use crate::error::{CoreError, CoreResult};
use crate::fs::FileSystem;
use crate::stream::{MemoryStream, Stream};

const EOCD_SIG: u32 = 0x0605_4b50;
const CD_SIG: u32 = 0x0201_4b50;
const LFH_SIG: u32 = 0x0403_4b50;
const MAX_EOCD_SEARCH: usize = 65_535 + 22;

const METHOD_STORE: u16 = 0;
const METHOD_DEFLATE: u16 = 8;

#[derive(Debug, Clone)]
struct ZipEntry {
    local_header_offset: usize,
    compressed_size: usize,
    uncompressed_size: usize,
    method: u16,
}

/// Read-only filesystem backed by an in-memory ZIP archive (e.g., `.pak`).
#[derive(Debug, Clone)]
pub struct ZipFileSystem {
    data: Vec<u8>,
    entries: BTreeMap<String, ZipEntry>,
}

fn raise(message: impl Into<String>) -> CoreError {
    CoreError::new("RuntimeError", message)
}

fn read_u16(bytes: &[u8], offset: usize) -> CoreResult<u16> {
    let slice = bytes
        .get(offset..offset + 2)
        .ok_or_else(|| raise("Truncated zip archive"))?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32(bytes: &[u8], offset: usize) -> CoreResult<u32> {
    let slice = bytes
        .get(offset..offset + 4)
        .ok_or_else(|| raise("Truncated zip archive"))?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn normalize_path(path: &str) -> Option<String> {
    let replaced = path.replace('\\', "/");
    let mut parts = Vec::new();
    for segment in replaced.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            return None;
        }
        parts.push(segment);
    }
    Some(parts.join("/"))
}

impl ZipFileSystem {
    /// Parses a ZIP archive already loaded into memory.
    pub fn from_bytes(data: Vec<u8>) -> CoreResult<Self> {
        if data.len() < 22 {
            return Err(raise("Zip archive is too small"));
        }
        let search_start = data.len().saturating_sub(MAX_EOCD_SEARCH);
        let mut eocd = None;
        for i in (search_start..=data.len() - 22).rev() {
            if read_u32(&data, i)? == EOCD_SIG {
                eocd = Some(i);
                break;
            }
        }
        let eocd = eocd.ok_or_else(|| raise("Zip end-of-central-directory record not found"))?;
        let entry_count = read_u16(&data, eocd + 10)? as usize;
        let cd_size = read_u32(&data, eocd + 12)? as usize;
        let cd_offset = read_u32(&data, eocd + 16)? as usize;
        let cd_end = cd_offset
            .checked_add(cd_size)
            .ok_or_else(|| raise("Zip central directory overflow"))?;
        if cd_end > data.len() {
            return Err(raise("Zip central directory exceeds archive length"));
        }

        let mut entries = BTreeMap::new();
        let mut cursor = cd_offset;
        for _ in 0..entry_count {
            if cursor + 46 > cd_end || read_u32(&data, cursor)? != CD_SIG {
                return Err(raise("Corrupt zip central directory entry"));
            }
            let method = read_u16(&data, cursor + 10)?;
            let compressed_size = read_u32(&data, cursor + 20)? as usize;
            let uncompressed_size = read_u32(&data, cursor + 24)? as usize;
            let name_len = read_u16(&data, cursor + 28)? as usize;
            let extra_len = read_u16(&data, cursor + 30)? as usize;
            let comment_len = read_u16(&data, cursor + 32)? as usize;
            let local_header_offset = read_u32(&data, cursor + 42)? as usize;

            let name_start = cursor + 46;
            let name_end = name_start
                .checked_add(name_len)
                .ok_or_else(|| raise("Zip entry name overflow"))?;
            if name_end > cd_end {
                return Err(raise("Truncated zip entry name"));
            }
            let raw_name = String::from_utf8_lossy(&data[name_start..name_end]);
            let is_dir = raw_name.ends_with('/');
            if !is_dir
                && let Some(normalized) = normalize_path(&raw_name)
                && !normalized.is_empty()
            {
                entries.insert(
                    normalized,
                    ZipEntry {
                        local_header_offset,
                        compressed_size,
                        uncompressed_size,
                        method,
                    },
                );
            }

            cursor = name_end
                .checked_add(extra_len)
                .and_then(|v| v.checked_add(comment_len))
                .ok_or_else(|| raise("Zip entry offset overflow"))?;
        }

        Ok(Self { data, entries })
    }

    fn read_entry(&self, entry: &ZipEntry) -> CoreResult<Vec<u8>> {
        let offset = entry.local_header_offset;
        if offset + 30 > self.data.len() || read_u32(&self.data, offset)? != LFH_SIG {
            return Err(raise("Corrupt zip local file header"));
        }
        let name_len = read_u16(&self.data, offset + 26)? as usize;
        let extra_len = read_u16(&self.data, offset + 28)? as usize;
        let data_start = offset
            .checked_add(30)
            .and_then(|v| v.checked_add(name_len))
            .and_then(|v| v.checked_add(extra_len))
            .ok_or_else(|| raise("Zip local file data overflow"))?;
        let data_end = data_start
            .checked_add(entry.compressed_size)
            .ok_or_else(|| raise("Zip entry size overflow"))?;
        let compressed = self
            .data
            .get(data_start..data_end)
            .ok_or_else(|| raise("Zip entry extends past archive end"))?;

        match entry.method {
            METHOD_STORE => Ok(compressed.to_vec()),
            METHOD_DEFLATE => {
                let mut decoder = DeflateDecoder::new(compressed);
                let mut out = Vec::with_capacity(entry.uncompressed_size);
                decoder
                    .read_to_end(&mut out)
                    .map_err(|e| raise(format!("Zip deflate error: {e}")))?;
                Ok(out)
            }
            other => Err(raise(format!("Unsupported zip compression method: {other}"))),
        }
    }
}

impl FileSystem for ZipFileSystem {
    fn enum_files(&self, path: &str) -> Vec<String> {
        let Some(dir) = normalize_path(path) else {
            return Vec::new();
        };
        let prefix = if dir.is_empty() {
            String::new()
        } else {
            format!("{dir}/")
        };
        let mut names = BTreeSet::new();
        for key in self.entries.keys() {
            let Some(rest) = key.strip_prefix(&prefix) else {
                continue;
            };
            let name = rest.split('/').next().unwrap_or(rest);
            if !name.is_empty() && !name.starts_with('.') {
                names.insert(name.to_owned());
            }
        }
        names.into_iter().collect()
    }

    fn open_for_reading(&self, path: &str) -> CoreResult<Box<dyn Stream>> {
        let normalized =
            normalize_path(path).ok_or_else(|| raise(format!("Invalid zip path: {path}")))?;
        let entry = self
            .entries
            .get(&normalized)
            .ok_or_else(|| raise(format!("File not found in zip: {path}")))?;
        let bytes = self.read_entry(entry)?;
        Ok(Box::new(MemoryStream::new(bytes, false)))
    }

    fn open_for_writing(&self, _path: &str) -> CoreResult<Box<dyn Stream>> {
        Err(raise("ZipFileSystem is read-only"))
    }

    fn file_exists(&self, path: &str) -> bool {
        normalize_path(path).is_some_and(|key| self.entries.contains_key(&key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::DeflateEncoder;
    use std::io::Write;

    fn build_zip(files: &[(&str, &[u8], u16)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut cd = Vec::new();
        for &(name, raw, method) in files {
            let local_offset = out.len() as u32;
            let payload = match method {
                METHOD_STORE => raw.to_vec(),
                METHOD_DEFLATE => {
                    let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
                    enc.write_all(raw).unwrap();
                    enc.finish().unwrap()
                }
                _ => unreachable!(),
            };
            let name_bytes = name.as_bytes();
            out.extend_from_slice(&LFH_SIG.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes()); // version needed
            out.extend_from_slice(&0u16.to_le_bytes()); // flags
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // mod time
            out.extend_from_slice(&0u16.to_le_bytes()); // mod date
            out.extend_from_slice(&0u32.to_le_bytes()); // crc32 (unchecked)
            out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // extra len
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(&payload);

            cd.extend_from_slice(&CD_SIG.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes()); // version made by
            cd.extend_from_slice(&20u16.to_le_bytes()); // version needed
            cd.extend_from_slice(&0u16.to_le_bytes()); // flags
            cd.extend_from_slice(&method.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes()); // mod time
            cd.extend_from_slice(&0u16.to_le_bytes()); // mod date
            cd.extend_from_slice(&0u32.to_le_bytes()); // crc32
            cd.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(raw.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes()); // extra len
            cd.extend_from_slice(&0u16.to_le_bytes()); // comment len
            cd.extend_from_slice(&0u16.to_le_bytes()); // disk number
            cd.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
            cd.extend_from_slice(&0u32.to_le_bytes()); // external attrs
            cd.extend_from_slice(&local_offset.to_le_bytes());
            cd.extend_from_slice(name_bytes);
        }
        let cd_offset = out.len() as u32;
        let cd_size = cd.len() as u32;
        out.extend_from_slice(&cd);
        out.extend_from_slice(&EOCD_SIG.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // disk
        out.extend_from_slice(&0u16.to_le_bytes()); // cd disk
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // comment len
        out
    }

    #[test]
    fn reads_store_and_deflate_entries() {
        let archive = build_zip(&[
            ("hello.txt", b"stored content", METHOD_STORE),
            (
                "dir/nested.txt",
                b"deflated content repeated repeated repeated",
                METHOD_DEFLATE,
            ),
        ]);
        let fs = ZipFileSystem::from_bytes(archive).unwrap();
        assert!(fs.file_exists("hello.txt"));
        assert!(fs.file_exists("/dir/nested.txt"));
        assert!(!fs.file_exists("missing.txt"));
        assert!(!fs.file_exists("../escape"));

        let mut s = fs.open_for_reading("hello.txt").unwrap();
        assert_eq!(s.read_all().unwrap(), b"stored content");
        let mut s = fs.open_for_reading("dir/nested.txt").unwrap();
        assert_eq!(
            s.read_all().unwrap(),
            b"deflated content repeated repeated repeated"
        );
        assert_eq!(fs.enum_files(""), vec!["dir", "hello.txt"]);
        assert_eq!(fs.enum_files("dir"), vec!["nested.txt"]);
        assert!(fs.open_for_writing("new.txt").is_err());
    }

    #[test]
    fn rejects_invalid_archives() {
        assert!(ZipFileSystem::from_bytes(Vec::new()).is_err());
        assert!(ZipFileSystem::from_bytes(vec![0; 64]).is_err());
    }
}
