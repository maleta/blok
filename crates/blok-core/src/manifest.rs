use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::container::is_safe_entry_name;
use crate::error::{BlokError, Result};

pub const MIMETYPE: &str = "application/x-blok+zip";
pub const FORMAT_VERSION: u64 = 0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EncryptionPolicy {
    #[default]
    Off,
    Optional,
    Required,
}

/// Slices visible to outside clients (CLI, MCP, other documents).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct External {
    #[serde(default)]
    pub read: Vec<String>,
    #[serde(default)]
    pub write: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Permissions {
    /// https origins the page may contact after the user confirms.
    #[serde(default)]
    pub network: Vec<String>,
}

/// `META-INF/manifest.json`. Unknown fields are ignored and kept in the file as written.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub format_version: u64,
    pub id: String,
    pub name: String,
    /// Page to open, a path under `app/`.
    #[serde(default = "default_entry")]
    pub entry: String,
    #[serde(default)]
    pub encryption: EncryptionPolicy,
    #[serde(default)]
    pub external: External,
    #[serde(default)]
    pub permissions: Permissions,
}

fn default_entry() -> String {
    "app/index.html".into()
}

/// Lowercase letter, then up to 63 of `a-z 0-9 _ -`.
pub fn is_slice_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some('a'..='z'))
        && name.len() <= 64
        && chars.all(|c| matches!(c, 'a'..='z' | '0'..='9' | '_' | '-'))
}

/// Parses and checks a manifest.
///
/// # Errors
/// `UnsupportedFormat` for another `formatVersion`, `InvalidManifest` listing every problem otherwise.
pub fn parse_manifest(bytes: &[u8]) -> Result<Manifest> {
    let raw: Value = serde_json::from_slice(bytes).map_err(|e| BlokError::InvalidManifest(vec![e.to_string()]))?;
    let version = raw.get("formatVersion");
    if version.and_then(Value::as_u64) != Some(FORMAT_VERSION) {
        return Err(BlokError::UnsupportedFormat(version.map_or("missing".into(), Value::to_string)));
    }
    let manifest: Manifest = serde_json::from_value(raw).map_err(|e| BlokError::InvalidManifest(vec![e.to_string()]))?;

    let mut problems = Vec::new();
    if uuid::Uuid::parse_str(&manifest.id).is_err() || manifest.id.len() != 36 || manifest.id != manifest.id.to_lowercase() {
        problems.push("id must be a lowercase hyphenated UUID".to_string());
    }
    if manifest.name.trim().is_empty() {
        problems.push("name must not be empty".into());
    }
    if !manifest.entry.starts_with("app/") || !is_safe_entry_name(&manifest.entry) {
        problems.push("entry must be a file path under app/".into());
    }
    for slice in manifest.external.read.iter().chain(&manifest.external.write) {
        if !is_slice_name(slice) {
            problems.push(format!("invalid slice name in external: {slice:?}"));
        }
    }
    for slice in &manifest.external.write {
        if !manifest.external.read.contains(slice) {
            problems.push(format!("external.write slice {slice:?} must also be in external.read"));
        }
    }
    for origin in &manifest.permissions.network {
        if !is_https_origin(origin) {
            problems.push(format!("permissions.network entry {origin:?} is not an https origin"));
        }
    }
    if problems.is_empty() { Ok(manifest) } else { Err(BlokError::InvalidManifest(problems)) }
}

/// `https://host` or `https://host:port` with a lowercase DNS name: no wildcard, no user info, nothing after the authority.
/// The value goes into a CSP header as is, so every other character is refused.
fn is_https_origin(value: &str) -> bool {
    let Some(authority) = value.strip_prefix("https://") else { return false };
    let (host, port) = authority.rsplit_once(':').map_or((authority, None), |(host, port)| (host, Some(port)));
    let is_label = |label: &str| {
        !label.is_empty()
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    };
    host.len() <= 253
        && host.split('.').all(is_label)
        && port.is_none_or(|port| (1..=5).contains(&port.len()) && port.bytes().all(|b| b.is_ascii_digit()))
}
