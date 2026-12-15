//! Error types returned by `foldclip-core`.

use std::path::PathBuf;

use thiserror::Error;

use crate::model::ClipKind;

/// Errors returned by `foldclip-core`.
#[derive(Debug, Error)]
pub enum FoldclipError {
    /// Filesystem I/O failure.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// A path argument is empty, missing a filename, or points to an unexpected file type.
    #[error("invalid path: {0}")]
    InvalidPath(String),

    /// Failed to serialize configuration into TOML.
    #[error("failed to serialize config: {0}")]
    ConfigSerialize(#[from] toml::ser::Error),

    /// Configuration values violate required invariants.
    #[error("invalid config: {0}")]
    InvalidConfig(String),

    /// Payload exceeds the configured byte limit for its clip kind.
    #[error("payload exceeds size limit for {kind:?}: {byte_size} bytes > {max_bytes} bytes")]
    PayloadTooLarge {
        /// Whether the payload was text or image.
        kind: ClipKind,
        /// Actual payload byte length.
        byte_size: u64,
        /// Configured upper limit in bytes.
        max_bytes: u64,
    },

    /// Image payload failed magic header or dimension validation.
    #[error("invalid image payload: {0}")]
    InvalidImage(String),

    /// UTC timestamp in milliseconds is outside the supported range.
    #[error("invalid UTC timestamp in milliseconds: {0}")]
    InvalidTimestamp(i64),

    /// Failed to serialize `Sidecar` metadata into TOML.
    #[error("failed to serialize sidecar metadata: {0}")]
    SidecarSerialize(#[source] toml::ser::Error),

    /// Failed to parse `Sidecar` metadata from TOML.
    #[error("failed to parse sidecar metadata: {0}")]
    SidecarParse(#[source] toml::de::Error),

    /// Target resource (`Snippet`, `Snippet Group`, etc.) does not exist.
    #[error("resource not found: {0}")]
    NotFound(String),

    /// Target resource already exists and cannot be overwritten.
    #[error("resource already exists: {0}")]
    AlreadyExists(String),

    /// Caller-supplied input violates a domain validation rule.
    #[error("invalid input: {0}")]
    InvalidInput(String),

    /// File payload is not valid UTF-8.
    #[error("invalid UTF-8 file at {}: {source}", path.display())]
    InvalidUtf8 {
        /// Path to the invalid UTF-8 file, relative to the `Sync Folder` root (POSIX `/`
        /// separators).
        path: PathBuf,
        /// Underlying UTF-8 I/O error.
        #[source]
        source: std::io::Error,
    },

    /// Failed to serialize `Snippet Group` `_folder.toml` metadata into TOML.
    #[error("failed to serialize snippet group metadata: {0}")]
    SnippetGroupMetadataSerialize(#[source] toml::ser::Error),

    /// Written clip failed post-write BLAKE3 verification.
    #[error(
        "written clip failed hash verification at {}: expected {expected_hash}, got {actual_hash}",
        path.display()
    )]
    WriteVerificationFailed {
        /// Relative path of the written clip file (POSIX `/` separators).
        path: PathBuf,
        /// Expected 64-character lowercase BLAKE3 hex digest.
        expected_hash: String,
        /// Actual BLAKE3 digest read back from disk.
        actual_hash: String,
    },

    /// Local cache SQLite operation failure.
    #[error("local cache error: {0}")]
    LocalCache(String),
}
