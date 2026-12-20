use std::path::PathBuf;

/// Every failure `blok-core` reports. `code()` is the stable name used across the CLI, MCP and the page API.
#[derive(Debug, thiserror::Error)]
pub enum BlokError {
    #[error("{0}")]
    InvalidContainer(String),
    #[error("invalid manifest.json: {}", .0.join("; "))]
    InvalidManifest(Vec<String>),
    #[error("unsupported formatVersion {0}")]
    UnsupportedFormat(String),
    #[error("{0}")]
    TooLarge(String),
    #[error("unknown slice \"{0}\"")]
    UnknownSlice(String),
    #[error("{message}: {}", .details.join("; "))]
    InvalidData { message: String, details: Vec<String> },
    #[error("patch failed: {0}")]
    PatchFailed(String),
    #[error("document is locked")]
    Locked,
    #[error("wrong passphrase")]
    BadPassphrase,
    #[error("this document was changed after Blok Player last saved it, without its passphrase; it is not opened")]
    Tampered,
    #[error("this document has no seal, so nothing shows that its page is the one you saved. If you sealed it before, this file is not that one: do not open it. A file from an earlier version that you trust can be sealed once with `blok seal <file>`")]
    Unsealed,
    #[error("this document does not allow encryption")]
    EncryptionOff,
    #[error("{0}")]
    EncryptionRequired(String),
    #[error("cannot write {}", .0.display())]
    ReadOnly(PathBuf),
    #[error("{} was changed by another program; use Save As to keep your version", .0.display())]
    ChangedOnDisk(PathBuf),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

impl BlokError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidContainer(_) => "INVALID_CONTAINER",
            Self::InvalidManifest(_) => "INVALID_MANIFEST",
            Self::UnsupportedFormat(_) => "UNSUPPORTED_FORMAT",
            Self::TooLarge(_) => "TOO_LARGE",
            Self::UnknownSlice(_) => "UNKNOWN_SLICE",
            Self::InvalidData { .. } => "INVALID_DATA",
            Self::PatchFailed(_) => "PATCH_FAILED",
            Self::Locked => "LOCKED",
            Self::BadPassphrase => "BAD_PASSPHRASE",
            Self::Tampered => "TAMPERED",
            Self::Unsealed => "UNSEALED",
            Self::EncryptionOff => "ENCRYPTION_OFF",
            Self::EncryptionRequired(_) => "ENCRYPTION_REQUIRED",
            Self::ReadOnly(_) => "READ_ONLY",
            Self::ChangedOnDisk(_) => "CHANGED_ON_DISK",
            Self::Io(_) => "IO",
        }
    }

    /// Individual violations (manifest or schema), empty for other errors.
    pub fn details(&self) -> &[String] {
        match self {
            Self::InvalidManifest(details) | Self::InvalidData { details, .. } => details,
            _ => &[],
        }
    }
}

pub type Result<T, E = BlokError> = std::result::Result<T, E>;
