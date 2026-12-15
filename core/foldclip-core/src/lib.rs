//! Core storage protocol, domain models, and sync-safe primitives for Foldclip.

pub mod config;
pub mod error;
pub mod model;
pub mod sync_folder;

pub use config::{
    ConfigLoadResult, ConfigWarning, DisplayConfig, HistoryConfig, SyncConfig,
    CURRENT_CONFIG_SCHEMA,
};
pub use error::FoldclipError;
pub use model::{
    ClipKind, ClipSummary, ClipZone, FoldGroup, SidecarMetadata, Snippet, SnippetGroup,
    SnippetSummary, SyncFolderStats,
};
pub use sync_folder::{
    atomic_write, is_syncthing_conflict, should_ignore_path, SyncFolder,
    DEFAULT_SYNC_FOLDER_GITIGNORE,
};
