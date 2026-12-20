//! Settings of the player that outside clients also read, so they can say why the player does not answer.

use std::io;
use std::path::PathBuf;

use serde_json::{Map, Value};

const OUTSIDE_ACCESS: &str = "outsideAccess";

/// `BLOK_SETTINGS` if set; otherwise `~/.blok/settings.json`.
pub fn settings_path() -> PathBuf {
    if let Some(path) = std::env::var_os("BLOK_SETTINGS") {
        return path.into();
    }
    dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")).join(".blok").join("settings.json")
}

/// Whether the user turned outside access on. Off without a readable settings file.
pub fn outside_access() -> bool {
    read().get(OUTSIDE_ACCESS).and_then(Value::as_bool).unwrap_or(false)
}

/// Stores the choice, keeping every other setting of a file that holds a JSON object.
///
/// # Errors
/// `Io` when the settings file cannot be written.
pub fn set_outside_access(on: bool) -> io::Result<()> {
    let mut settings = read();
    settings.insert(OUTSIDE_ACCESS.into(), on.into());
    let path = settings_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut json = serde_json::to_vec_pretty(&settings).map_err(io::Error::other)?;
    json.push(b'\n');
    std::fs::write(path, json)
}

fn read() -> Map<String, Value> {
    std::fs::read(settings_path()).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}
