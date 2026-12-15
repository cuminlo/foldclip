//! Flat error surface exported to Swift / Kotlin.
//!
//! `foldclip-core` has a single crate-wide `FoldclipError`; this module maps it one-to-one onto
//! [`CoreError`] so foreign callers get typed variants with plain-data fields (no `std::io::Error`
//! or `toml` types crossing the FFI boundary).

use uniffi::UnexpectedUniFFICallbackError;

use crate::types::ClipKind;

/// Error returned by every `foldclip-ffi` call.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum CoreError {
    /// Filesystem failure (permissions, disk full, missing directory, ...).
    #[error("I/O error: {message}")]
    Io {
        /// Operating-system error text.
        message: String,
    },
    /// A path is empty, escapes the `Sync Folder`, or is otherwise malformed.
    #[error("invalid path: {message}")]
    InvalidPath {
        /// Description of the rejected path.
        message: String,
    },
    /// `config.toml` contains an invalid value.
    #[error("invalid config: {message}")]
    InvalidConfig {
        /// Offending field and accepted range.
        message: String,
    },
    /// A clip exceeds the configured size limit for its kind.
    #[error("{kind} payload of {byte_size} bytes exceeds the {max_bytes} byte limit")]
    PayloadTooLarge {
        /// Whether the rejected payload was text or an image.
        kind: ClipKind,
        /// Rejected payload size in bytes.
        byte_size: u64,
        /// Configured limit in bytes.
        max_bytes: u64,
    },
    /// Image bytes could not be decoded.
    #[error("invalid image: {message}")]
    InvalidImage {
        /// Decoder error text.
        message: String,
    },
    /// A timestamp outside the supported range.
    #[error("invalid timestamp: {value_ms}")]
    InvalidTimestamp {
        /// Rejected UTC timestamp in milliseconds.
        value_ms: i64,
    },
    /// A clip, snippet, or snippet group does not exist.
    #[error("not found: {message}")]
    NotFound {
        /// What was looked up and where.
        message: String,
    },
    /// A snippet group or snippet already exists with the same identity.
    #[error("already exists: {message}")]
    AlreadyExists {
        /// Description of the conflicting item.
        message: String,
    },
    /// A request failed validation (empty title, bad group id, ...).
    #[error("invalid input: {message}")]
    InvalidInput {
        /// Validation failure description.
        message: String,
    },
    /// A text clip on disk is not valid UTF-8.
    #[error("{path} is not valid UTF-8: {message}")]
    InvalidUtf8 {
        /// Path relative to the `Sync Folder` root (POSIX separators).
        path: String,
        /// Underlying I/O error text.
        message: String,
    },
    /// A freshly written file did not re-read with the expected hash.
    #[error("write verification failed for {path}: expected {expected_hash}, got {actual_hash}")]
    WriteVerificationFailed {
        /// Path relative to the `Sync Folder` root (POSIX separators).
        path: String,
        /// Expected BLAKE3 hex digest.
        expected_hash: String,
        /// Digest that was read back.
        actual_hash: String,
    },
    /// SQLite / `Local Cache` failure.
    #[error("local cache error: {message}")]
    LocalCache {
        /// Storage error text.
        message: String,
    },
    /// A `config.toml`, `Sidecar`, or snippet metadata document could not be (de)serialized.
    #[error("serialization error: {message}")]
    Serialization {
        /// Serializer or parser error text.
        message: String,
    },
    /// A foreign [`crate::CoreEventListener`] threw or panicked while handling an event.
    #[error("event listener failed: {message}")]
    ListenerFailed {
        /// Description of the foreign failure.
        message: String,
    },
}

impl From<foldclip_core::FoldclipError> for CoreError {
    fn from(err: foldclip_core::FoldclipError) -> Self {
        use foldclip_core::FoldclipError as Core;
        match err {
            Core::Io(err) => Self::Io {
                message: err.to_string(),
            },
            Core::InvalidPath(message) => Self::InvalidPath { message },
            Core::ConfigSerialize(err) => Self::Serialization {
                message: err.to_string(),
            },
            Core::InvalidConfig(message) => Self::InvalidConfig { message },
            Core::PayloadTooLarge {
                kind,
                byte_size,
                max_bytes,
            } => Self::PayloadTooLarge {
                kind: ClipKind::from(kind),
                byte_size,
                max_bytes,
            },
            Core::InvalidImage(message) => Self::InvalidImage { message },
            Core::InvalidTimestamp(value_ms) => Self::InvalidTimestamp { value_ms },
            Core::SidecarSerialize(err) | Core::SnippetGroupMetadataSerialize(err) => {
                Self::Serialization {
                    message: err.to_string(),
                }
            }
            Core::SidecarParse(err) => Self::Serialization {
                message: err.to_string(),
            },
            Core::NotFound(message) => Self::NotFound { message },
            Core::AlreadyExists(message) => Self::AlreadyExists { message },
            Core::InvalidInput(message) => Self::InvalidInput { message },
            Core::InvalidUtf8 { path, source } => Self::InvalidUtf8 {
                path: path.to_string_lossy().into_owned(),
                message: source.to_string(),
            },
            Core::WriteVerificationFailed {
                path,
                expected_hash,
                actual_hash,
            } => Self::WriteVerificationFailed {
                path: path.to_string_lossy().into_owned(),
                expected_hash,
                actual_hash,
            },
            Core::LocalCache(message) => Self::LocalCache { message },
        }
    }
}

impl From<UnexpectedUniFFICallbackError> for CoreError {
    fn from(err: UnexpectedUniFFICallbackError) -> Self {
        Self::ListenerFailed {
            message: err.to_string(),
        }
    }
}
