use thiserror::Error;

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
}
