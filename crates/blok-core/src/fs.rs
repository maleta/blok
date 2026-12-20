use std::fs::{self, OpenOptions};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::error::{BlokError, Result};

/// Writes a new temporary file next to `path`, flushes it, then renames it over `path`, so readers never see
/// a partial file. Keeps the permissions of an existing file.
///
/// # Errors
/// `ReadOnly` when the location cannot be written, `Io` otherwise.
pub fn write_file_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = tmp_path(path);
    // `create_new` never follows a symlink or reuses a file somebody else put at that name.
    let result = OpenOptions::new().write(true).create_new(true).open(&tmp).and_then(|mut file| {
        let written = (|| -> io::Result<()> {
            if let Ok(meta) = fs::metadata(path) {
                file.set_permissions(meta.permissions())?;
            }
            file.write_all(bytes)?;
            file.sync_all()?;
            drop(file);
            rename_with_retry(&tmp, path)?;
            sync_parent(path);
            Ok(())
        })();
        if written.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        written
    });
    result.map_err(|err| match err.kind() {
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => BlokError::ReadOnly(path.to_path_buf()),
        _ => BlokError::Io(err),
    })
}

/// `<file>.<random>.tmp` in the same folder.
fn tmp_path(path: &Path) -> PathBuf {
    let mut random = [0u8; 8];
    getrandom::fill(&mut random).expect("OS random number generator unavailable");
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{:016x}.tmp", u64::from_le_bytes(random)));
    path.with_file_name(name)
}

/// What a file held when this process last read or wrote it, to notice other writers.
#[derive(Debug)]
pub(crate) struct DiskState {
    path: PathBuf,
    len: u64,
    modified: Option<SystemTime>,
    hash: u64,
}

impl DiskState {
    /// State of `path` right after reading or writing `bytes` there.
    pub(crate) fn of(path: &Path, bytes: &[u8]) -> Self {
        let modified = fs::metadata(path).and_then(|m| m.modified()).ok();
        Self { path: path.to_path_buf(), len: bytes.len() as u64, modified, hash: content_hash(bytes) }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// True when the file now holds other content. A deleted file counts as unchanged.
    pub(crate) fn changed(&self) -> io::Result<bool> {
        let meta = match fs::metadata(&self.path) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
            other => other?,
        };
        if meta.len() == self.len && self.modified.is_some() && meta.modified().ok() == self.modified {
            return Ok(false);
        }
        // Sync tools touch files without changing them.
        Ok(content_hash(&fs::read(&self.path)?) != self.hash)
    }
}

fn content_hash(bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

fn rename_with_retry(from: &Path, to: &Path) -> io::Result<()> {
    // Windows refuses a rename while antivirus or the indexer holds the target open.
    #[cfg(windows)]
    for attempt in 0..10u32 {
        match fs::rename(from, to) {
            Err(err) if err.kind() == io::ErrorKind::PermissionDenied => {
                std::thread::sleep(std::time::Duration::from_millis(20 << attempt.min(5)));
            }
            other => return other,
        }
    }
    fs::rename(from, to)
}

/// Makes the rename durable on POSIX; Windows has no directory handles to sync.
fn sync_parent(path: &Path) {
    #[cfg(unix)]
    if let Some(dir) = path.parent().and_then(|p| fs::File::open(if p.as_os_str().is_empty() { Path::new(".") } else { p }).ok()) {
        let _ = dir.sync_all();
    }
    #[cfg(not(unix))]
    let _ = path;
}
