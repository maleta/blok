use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::error::{BlokError, Result};
use crate::manifest::MIMETYPE;

pub const MAX_ENTRIES: usize = 10_000;
pub const MAX_ENTRY_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_TOTAL_BYTES: u64 = 256 * 1024 * 1024;

/// Raw entries of a container by name, `mimetype` excluded.
pub type Entries = BTreeMap<String, Vec<u8>>;

const GROUPS: [&str; 4] = ["META-INF/manifest.json", "META-INF/", "app/", "data/"];

/// Relative POSIX path without empty, `.` or `..` segments, backslashes, drive letters or NUL.
pub fn is_safe_entry_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 512
        && !name.starts_with('/')
        && !name.contains(['\\', ':', '\0'])
        && name.split('/').all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

/// True when the bytes start with a stored `mimetype` entry holding the blok media type, the file's magic number.
pub fn has_blok_signature(bytes: &[u8]) -> bool {
    if bytes.len() < 38 || &bytes[..4] != b"PK\x03\x04" {
        return false;
    }
    let u16_at = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]) as usize;
    let (method, name_len, extra_len) = (u16_at(8), u16_at(26), u16_at(28));
    if method != 0 || name_len != 8 || &bytes[30..38] != b"mimetype" {
        return false;
    }
    let start = 30 + name_len + extra_len;
    bytes.get(start..start + MIMETYPE.len()) == Some(MIMETYPE.as_bytes())
}

/// Unpacks a container, enforcing the signature, safe unique names and size limits.
///
/// # Errors
/// `InvalidContainer` or `TooLarge`.
pub fn read_container(bytes: &[u8]) -> Result<Entries> {
    if !has_blok_signature(bytes) {
        return Err(BlokError::InvalidContainer(format!(
            "not a .blok file: the first entry must be a stored \"mimetype\" containing {MIMETYPE}"
        )));
    }
    let corrupt = |e: zip::result::ZipError| BlokError::InvalidContainer(format!("corrupt ZIP: {e}"));
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(corrupt)?;
    // Duplicate names, local/central header mismatches and overlapping entries let two readers see different files.
    archive.validate_header_consistency().map_err(corrupt)?;
    if archive.len() > MAX_ENTRIES {
        return Err(BlokError::TooLarge(format!("more than {MAX_ENTRIES} entries")));
    }
    let mut entries = Entries::new();
    let mut total = 0u64;
    for i in 0..archive.len() {
        let mut file = archive.by_index(i).map_err(corrupt)?;
        if file.is_dir() {
            continue;
        }
        let name = file.name().map_err(corrupt)?.to_string();
        if !is_safe_entry_name(&name) {
            return Err(BlokError::InvalidContainer(format!("unsafe entry name: {name:?}")));
        }
        if file.size() > MAX_ENTRY_BYTES {
            return Err(BlokError::TooLarge(format!("entry too large: {name}")));
        }
        // The declared size can lie: allocate as bytes arrive and cap what is actually inflated.
        let mut data = Vec::new();
        file.by_ref().take(MAX_ENTRY_BYTES + 1).read_to_end(&mut data).map_err(|e| BlokError::InvalidContainer(format!("corrupt entry {name}: {e}")))?;
        total += data.len() as u64;
        if data.len() as u64 > MAX_ENTRY_BYTES || total > MAX_TOTAL_BYTES {
            return Err(BlokError::TooLarge("container content too large".into()));
        }
        if entries.insert(name.clone(), data).is_some() {
            return Err(BlokError::InvalidContainer(format!("duplicate entry: {name}")));
        }
    }
    entries.remove("mimetype");
    Ok(entries)
}

/// Packs entries: `mimetype` first and stored, then the manifest, the rest of `META-INF/`, `app/`, `data/`
/// and anything else, each group in name order. Names in `stored` are written uncompressed.
///
/// # Errors
/// `InvalidContainer` for an unsafe entry name.
pub fn write_container(entries: &Entries, stored: &BTreeSet<String>) -> Result<Vec<u8>> {
    let mut names: Vec<&String> = entries.keys().filter(|n| n.as_str() != "mimetype").collect();
    names.sort_by_key(|n| (group(n), n.as_str()));

    let store = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflate = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let fail = |e: zip::result::ZipError| BlokError::InvalidContainer(format!("cannot write ZIP: {e}"));

    zip.start_file("mimetype", store).map_err(fail)?;
    zip.write_all(MIMETYPE.as_bytes())?;
    for name in names {
        if !is_safe_entry_name(name) {
            return Err(BlokError::InvalidContainer(format!("unsafe entry name: {name:?}")));
        }
        zip.start_file(name.as_str(), if stored.contains(name) { store } else { deflate }).map_err(fail)?;
        zip.write_all(&entries[name])?;
    }
    Ok(zip.finish().map_err(fail)?.into_inner())
}

fn group(name: &str) -> usize {
    GROUPS
        .iter()
        .position(|prefix| name == *prefix || (prefix.ends_with('/') && name.starts_with(prefix)))
        .unwrap_or(GROUPS.len())
}
