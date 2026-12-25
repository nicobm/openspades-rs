//! Port of `Sources/Core/IFileSystem.h`, `DirectoryFileSystem.*`,
//! `FileManager.*` and (later) `ZipFileSystem.*`.
//!
//! `FileManager` is a process-wide registry in the original, and stays one
//! here: the game configures it once at startup and every subsystem resolves
//! resources through it. The registry is behind a `Mutex`; streams are opened
//! while holding the lock and then handed out, so long reads do not keep it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use crate::error::{CoreError, CoreResult};
use crate::stream::{FileStream, Stream};

fn raise(message: impl Into<String>) -> CoreError {
    CoreError::new("RuntimeError", message)
}

pub trait FileSystem: Send + Sync {
    fn enum_files(&self, path: &str) -> Vec<String>;
    fn open_for_reading(&self, path: &str) -> CoreResult<Box<dyn Stream>>;
    fn open_for_writing(&self, path: &str) -> CoreResult<Box<dyn Stream>>;
    fn file_exists(&self, path: &str) -> bool;
}

/// A directory on the real filesystem, optionally writable.
#[derive(Debug, Clone)]
pub struct DirectoryFileSystem {
    root: PathBuf,
    can_write: bool,
}

impl DirectoryFileSystem {
    pub fn new(root: impl Into<PathBuf>, can_write: bool) -> Self {
        Self {
            root: root.into(),
            can_write,
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn can_write(&self) -> bool {
        self.can_write
    }

    fn path_to_physical(&self, logical: &str) -> PathBuf {
        // The original concatenates `root + '/' + logical`; using `join` would
        // let an absolute `logical` escape the root, so keep the same literal
        // concatenation (a leading '/' stays inside the root).
        PathBuf::from(format!("{}/{}", self.root.display(), logical))
    }
}

impl FileSystem for DirectoryFileSystem {
    fn enum_files(&self, path: &str) -> Vec<String> {
        let dir = self.path_to_physical(path);
        let mut out = Vec::new();
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(_) => return out,
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            // The original skips "." and ".." (and every hidden entry) on
            // POSIX, and only "."/".." on Windows. Skipping all dotfiles is
            // the POSIX behavior, which is the target platform.
            if name.starts_with('.') {
                continue;
            }
            out.push(name.to_owned());
        }
        out
    }

    fn open_for_reading(&self, path: &str) -> CoreResult<Box<dyn Stream>> {
        let physical = self.path_to_physical(path);
        Ok(Box::new(FileStream::open_read(physical)?))
    }

    fn open_for_writing(&self, path: &str) -> CoreResult<Box<dyn Stream>> {
        if !self.can_write {
            return Err(raise(format!(
                "Writing prohibited for root path '{}'",
                self.root.display()
            )));
        }
        let physical = self.path_to_physical(path);
        Ok(Box::new(FileStream::open_write(physical)?))
    }

    fn file_exists(&self, path: &str) -> bool {
        self.path_to_physical(path).is_file()
    }
}

static FILE_SYSTEMS: OnceLock<Mutex<Vec<Arc<dyn FileSystem>>>> = OnceLock::new();

fn registry() -> &'static Mutex<Vec<Arc<dyn FileSystem>>> {
    FILE_SYSTEMS.get_or_init(|| Mutex::new(Vec::new()))
}

/// Port of `FileManager::AddFileSystem`.
pub fn add_file_system(fs: Arc<dyn FileSystem>) {
    append_file_system(fs);
}

/// Port of `FileManager::AppendFileSystem`.
pub fn append_file_system(fs: Arc<dyn FileSystem>) {
    registry().lock().unwrap().push(fs);
}

/// Port of `FileManager::PrependFileSystem`.
pub fn prepend_file_system(fs: Arc<dyn FileSystem>) {
    registry().lock().unwrap().insert(0, fs);
}

/// Removes every registered filesystem.
pub fn close() {
    registry().lock().unwrap().clear();
}

/// Port of `FileManager::FileExists`, including the `.weak` fallback.
pub fn file_exists(path: &str) -> bool {
    if path.is_empty() {
        return false;
    }
    let systems = registry().lock().unwrap();
    if systems.iter().any(|fs| fs.file_exists(path)) {
        return true;
    }
    let weak = format!("{path}.weak");
    systems.iter().any(|fs| fs.file_exists(&weak))
}

/// Port of `FileManager::OpenForReading`, including the `.weak` fallback.
pub fn open_for_reading(path: &str) -> CoreResult<Box<dyn Stream>> {
    if path.is_empty() {
        return Err(raise("File not found: "));
    }
    let systems = registry().lock().unwrap();
    for fs in systems.iter() {
        if fs.file_exists(path) {
            return fs.open_for_reading(path);
        }
    }
    let weak = format!("{path}.weak");
    for fs in systems.iter() {
        if fs.file_exists(&weak) {
            return fs.open_for_reading(&weak);
        }
    }
    Err(raise(format!("File not found: {path}")))
}

/// Port of `FileManager::OpenForWriting`.
pub fn open_for_writing(path: &str) -> CoreResult<Box<dyn Stream>> {
    if path.is_empty() {
        return Err(raise("File not found: "));
    }
    let systems = registry().lock().unwrap();
    for fs in systems.iter() {
        if fs.file_exists(path) {
            return fs.open_for_writing(path);
        }
    }
    // No existing file: create it in the first writable filesystem.
    for fs in systems.iter() {
        if let Ok(stream) = fs.open_for_writing(path) {
            return Ok(stream);
        }
    }
    Err(raise("No filesystem is writable"))
}

/// Port of `FileManager::ReadAllBytes`.
pub fn read_all_bytes(path: &str) -> CoreResult<Vec<u8>> {
    let mut stream = open_for_reading(path)?;
    stream.read_all()
}

/// Port of `FileManager::EnumFiles`: union of every filesystem, sorted by name.
pub fn enum_files(path: &str) -> Vec<String> {
    let systems = registry().lock().unwrap();
    let mut set = BTreeSet::new();
    for fs in systems.iter() {
        for name in fs.enum_files(path) {
            set.insert(name);
        }
    }
    set.into_iter().collect()
}

/// Serializes tests that mutate the global file manager.
#[cfg(test)]
pub(crate) fn test_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "osp-fs-{tag}-{}-{}",
            std::process::id(),
            crate::math::sample_random()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn directory_read_write_exists() {
        let dir = temp_dir("rw");
        let fs = DirectoryFileSystem::new(&dir, true);
        assert!(!fs.file_exists("a/b.txt"));
        {
            let mut s = fs.open_for_writing("a/b.txt").unwrap();
            s.write(b"hello").unwrap();
            s.flush().unwrap();
        }
        assert!(fs.file_exists("a/b.txt"));
        let mut s = fs.open_for_reading("a/b.txt").unwrap();
        assert_eq!(s.read_all().unwrap(), b"hello");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn read_only_filesystem_rejects_writes() {
        let dir = temp_dir("ro");
        let fs = DirectoryFileSystem::new(&dir, false);
        assert!(fs.open_for_writing("x").is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn enum_skips_dotfiles_and_sorts_in_manager() {
        let dir = temp_dir("enum");
        std::fs::write(dir.join("b.txt"), b"").unwrap();
        std::fs::write(dir.join("a.txt"), b"").unwrap();
        std::fs::write(dir.join(".hidden"), b"").unwrap();
        let fs = DirectoryFileSystem::new(&dir, false);
        let mut names = fs.enum_files("");
        names.sort();
        assert_eq!(names, vec!["a.txt", "b.txt"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn manager_weak_fallback_and_order() {
        let _guard = test_lock();
        close();
        let dir = temp_dir("mgr");
        std::fs::write(dir.join("cfg.weak"), b"weak!").unwrap();
        std::fs::write(dir.join("plain.txt"), b"plain").unwrap();
        add_file_system(Arc::new(DirectoryFileSystem::new(&dir, false)));
        assert!(file_exists("cfg"));
        assert!(file_exists("plain.txt"));
        assert_eq!(read_all_bytes("cfg").unwrap(), b"weak!");
        assert_eq!(read_all_bytes("plain.txt").unwrap(), b"plain");
        assert_eq!(enum_files("").len(), 2);
        assert!(open_for_reading("missing").is_err());
        close();
        let _ = std::fs::remove_dir_all(dir);
    }
}
