//! Browser profiles of one run of the player. A page can write into its profile (localStorage, IndexedDB),
//! so a profile must not outlive the run: every profile sits in one folder that goes when the player exits,
//! and what a killed player left goes when the next one starts. On Linux the folder is in the user's runtime
//! directory when there is a sound one, which keeps it in memory.
//!
//! macOS keeps profiles in data stores instead of folders; `documents` handles those.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use tauri::{AppHandle, Manager, Runtime};

#[derive(Default)]
pub struct Profiles {
    /// Folder of this run, made on first use; `None` inside when no folder could be made.
    run: OnceLock<Option<PathBuf>>,
    /// The player's local data folder, which holds profiles only.
    local: OnceLock<Option<PathBuf>>,
}

impl Profiles {
    /// Profile of every window without network; `None` when no folder could be made.
    #[cfg(not(target_os = "macos"))]
    pub fn shared<R: Runtime>(&self, app: &AppHandle<R>) -> Option<PathBuf> {
        Some(self.run(app)?.join("shared"))
    }

    /// Profile of one document window with network access.
    pub fn of_document<R: Runtime>(&self, app: &AppHandle<R>, key: &str) -> Option<PathBuf> {
        Some(self.run(app)?.join(format!("net-{key}")))
    }

    pub fn remove_document<R: Runtime>(&self, app: &AppHandle<R>, key: &str) {
        if let Some(profile) = self.of_document(app, key) {
            remove(&profile);
        }
    }

    /// Removes every profile of this run, when the player exits. Without a run folder the webview used the
    /// local data folder itself, so that goes too.
    pub fn remove_all(&self) {
        match self.run.get() {
            Some(Some(run)) => remove(run),
            Some(None) => {
                if let Some(Some(local)) = self.local.get() {
                    remove(local);
                }
            }
            None => {}
        }
    }

    /// The folder of this run. The first call removes what earlier runs left and makes it.
    fn run<R: Runtime>(&self, app: &AppHandle<R>) -> Option<&PathBuf> {
        self.run
            .get_or_init(|| {
                if cfg!(target_os = "macos") {
                    return None;
                }
                let local = self.local.get_or_init(|| app.path().app_local_data_dir().ok()).clone();
                let local_profiles = local.as_ref().map(|dir| dir.join("profiles"));
                // Earlier versions kept the profile in the local data folder itself.
                if let Some(local) = &local {
                    remove_children(local, |name| name != "profiles");
                }
                let bases = [runtime_dir().map(|dir| dir.join("blok-player")), local_profiles];
                for base in bases.iter().flatten() {
                    remove_children(base, |name| !owner_runs(name));
                }
                bases.into_iter().flatten().find_map(|base| {
                    let run = base.join(format!("{}-{}", std::process::id(), crate::short_id()));
                    create_private(&run).ok().map(|()| run)
                })
            })
            .as_ref()
    }
}

/// True when the run folder `name` (`<pid>-<id>`) belongs to a player that still runs. Two players can run
/// when the single-instance check has no session bus to work with, and one must not remove the other's profiles.
fn owner_runs(name: &str) -> bool {
    let pid = name.split('-').next().unwrap_or_default();
    cfg!(target_os = "linux") && !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()) && Path::new("/proc").join(pid).exists()
}

/// The per-user directory that lives in memory and ends with the login session: `XDG_RUNTIME_DIR`, when it is
/// this user's and closed to others, as the XDG rules require.
fn runtime_dir() -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        let dir = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
        let meta = std::fs::metadata(&dir).ok()?;
        let own = std::fs::metadata("/proc/self").ok()?.uid();
        (dir.is_absolute() && meta.is_dir() && meta.uid() == own && meta.mode() & 0o077 == 0).then_some(dir)
    }
    #[cfg(not(target_os = "linux"))]
    None
}

fn create_private(dir: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

fn remove_children(dir: &Path, which: impl Fn(&str) -> bool) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if which(&entry.file_name().to_string_lossy()) {
            remove(&entry.path());
        }
    }
}

/// Removes a folder or file. On Windows the browser processes of a window that just closed hold their files
/// for a moment, so removal is tried for up to two seconds.
fn remove(path: &Path) {
    let attempts = if cfg!(windows) { 20 } else { 1 };
    for attempt in 0..attempts {
        let gone = match std::fs::symlink_metadata(path) {
            Err(_) => true,
            Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(path).is_ok(),
            Ok(_) => std::fs::remove_file(path).is_ok(),
        };
        if gone {
            return;
        }
        if attempt + 1 < attempts {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_folders_of_running_players_are_kept() {
        assert_eq!(owner_runs(&format!("{}-abc", std::process::id())), cfg!(target_os = "linux"));
        assert!(!owner_runs("4294967295-abc"));
        assert!(!owner_runs("shared"));
        assert!(!owner_runs("-abc"));
    }

    #[test]
    fn removes_what_the_filter_names() {
        let dir = std::env::temp_dir().join(format!("blok-profile-test-{}", crate::short_id()));
        create_private(&dir.join("old/deep")).expect("temp folder is writable");
        create_private(&dir.join("profiles")).expect("temp folder is writable");
        std::fs::write(dir.join("file"), "x").expect("temp folder is writable");
        remove_children(&dir, |name| name != "profiles");
        let left: Vec<_> = std::fs::read_dir(&dir).expect("folder exists").flatten().map(|e| e.file_name()).collect();
        assert_eq!(left, ["profiles"]);
        remove(&dir);
        assert!(!dir.exists());
    }
}
