//! Methods the player serves, with their parameters and results.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Names the client in approval prompts; the program path from the OS is shown beside it.
pub const HELLO: &str = "hello";
/// Documents open in the player, with the slices each exposes.
pub const LIST_DOCUMENTS: &str = "list_documents";
/// Name and exposed slices of a document, with their schemas; needs no approval.
pub const DESCRIBE: &str = "describe";
/// Value of one exposed slice; asks the user once per grant.
pub const READ_SLICE: &str = "read_slice";
/// Applies an RFC 6902 patch to one writable slice, validates and saves it; asks the user once per grant.
pub const WRITE_SLICE: &str = "write_slice";
/// Opens the document if needed and asks the user for its passphrase in the player.
pub const UNLOCK: &str = "unlock";
/// Closes the document, which drops its key and revokes every grant on it.
pub const LOCK: &str = "lock";

/// Error codes beyond those of `blok-core`.
pub mod codes {
    pub const DENIED: &str = "DENIED";
    pub const NOT_EXTERNAL: &str = "NOT_EXTERNAL";
    pub const NOT_FOUND: &str = "NOT_FOUND";
    pub const BAD_REQUEST: &str = "BAD_REQUEST";
    pub const UNAVAILABLE: &str = "PLAYER_UNAVAILABLE";
    pub const OFF: &str = "OUTSIDE_ACCESS_OFF";
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Hello {
    pub client: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HelloResult {
    pub player: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DocumentInfo {
    pub path: PathBuf,
    pub name: String,
    pub id: String,
    /// Shown in a window, as opposed to opened in the background for an outside client.
    pub window: bool,
    pub encrypted: bool,
    pub locked: bool,
    pub read: Vec<String>,
    pub write: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PathParams {
    pub path: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Description {
    pub path: PathBuf,
    pub name: String,
    pub id: String,
    pub encrypted: bool,
    pub slices: Vec<SliceInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SliceInfo {
    pub name: String,
    pub writable: bool,
    pub schema: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReadParams {
    pub path: PathBuf,
    pub slice: String,
    /// From an earlier result; lets a new connection from the same program reuse that grant.
    #[serde(default)]
    pub token: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WriteParams {
    pub path: PathBuf,
    pub slice: String,
    /// RFC 6902 operations.
    pub patch: Value,
    #[serde(default)]
    pub token: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SliceValue {
    pub value: Value,
    /// Grant token, valid until the grant ends.
    pub token: String,
}
