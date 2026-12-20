use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use blok_core::{write_file_atomic, BlokError};

use crate::{pack, Source};

const POLL: Duration = Duration::from_millis(300);

/// Packs the folder and opens the result in Blok Player, then again after every change, until interrupted.
/// The document keeps one id for the whole run. A failed pack is reported and the next change tries again.
///
/// # Errors
/// `Io` when Blok Player cannot be found or the folder cannot be read.
pub fn run(source: &Source, output: Option<PathBuf>) -> Result<(), BlokError> {
    let player = blok_ipc::find_player()
        .ok_or_else(|| BlokError::Io(std::io::Error::new(std::io::ErrorKind::NotFound, "Blok Player not found; set BLOK_PLAYER")))?;
    let id = uuid::Uuid::new_v4().to_string();
    let mut output = output;
    let mut seen = None;
    loop {
        // After the first look, a folder that cannot be listed is in the middle of a rebuild: look again.
        let now = match fingerprint(&source.dir) {
            Err(err) if seen.is_none() => return Err(err),
            Err(_) => seen.clone(),
            Ok(now) => Some(now),
        };
        if seen != now {
            seen = now;
            match pack_once(source, &id, &mut output) {
                Ok(file) => {
                    eprintln!("packed -> {}", file.display());
                    let mut launched = std::process::Command::new(&player).arg(file).spawn()?;
                    // A launch that hands the file to a running player exits at once and must be reaped.
                    std::thread::spawn(move || launched.wait());
                }
                Err(err) => {
                    eprintln!("blok: {err}");
                    for detail in err.details() {
                        eprintln!("  - {detail}");
                    }
                }
            }
        }
        std::thread::sleep(POLL);
    }
}

/// Packs into `output`, choosing a file in the temporary folder the first time when none was given.
fn pack_once<'a>(source: &Source, id: &str, output: &'a mut Option<PathBuf>) -> Result<&'a Path, BlokError> {
    let doc = source.document(id)?;
    let file = output.get_or_insert_with(|| {
        // Two projects with one name must not share a file.
        let mut folder = DefaultHasher::new();
        source.dir.canonicalize().unwrap_or_else(|_| source.dir.clone()).hash(&mut folder);
        std::env::temp_dir().join(format!("dev-{:08x}-{}", folder.finish() as u32, pack::file_name(&doc.manifest().name)))
    });
    pack::outside_source(&source.dir, file)?;
    write_file_atomic(file, &doc.to_bytes(true)?)?;
    crate::report_network(&doc);
    Ok(file)
}

/// Size and modification time of every file the packer would read.
fn fingerprint(dir: &Path) -> Result<BTreeMap<String, (u64, Option<SystemTime>)>, BlokError> {
    let mut files = Vec::new();
    pack::walk(dir, "", &mut files)?;
    let mut state = BTreeMap::new();
    for rel in files {
        // A file can vanish between the listing and this read while an editor or bundler rewrites the folder.
        if let Ok(meta) = std::fs::metadata(dir.join(&rel)) {
            state.insert(rel, (meta.len(), meta.modified().ok()));
        }
    }
    Ok(state)
}
