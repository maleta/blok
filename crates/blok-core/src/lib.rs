//! The `.blok` container: a ZIP holding an HTML app, JSON Schemas and JSON data slices,
//! with optional envelope encryption of the data. See `spec/format-v0.md`.

mod container;
mod crypto;
mod document;
mod error;
mod fs;
mod manifest;
mod schema;

pub use container::{has_blok_signature, is_safe_entry_name, read_container, write_container, Entries, MAX_ENTRIES, MAX_ENTRY_BYTES, MAX_TOTAL_BYTES};
pub use crypto::{KeyFile, ScryptParams, SCRYPT_DEFAULTS};
pub use document::{BlokDocument, KEYS_ENTRY, MANIFEST_ENTRY, SEAL_ENTRY};
pub use error::{BlokError, Result};
pub use fs::write_file_atomic;
pub use json_patch::Patch;
pub use manifest::{is_slice_name, parse_manifest, EncryptionPolicy, External, Manifest, Permissions, FORMAT_VERSION, MIMETYPE};
