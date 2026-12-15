//! Core storage protocol, domain models, and sync-safe primitives for Foldclip.

pub mod clip;
pub mod config;
pub mod error;
pub mod image_meta;
pub mod model;
pub mod sidecar;
pub mod sync_folder;

pub use clip::{
    blake3_hex, format_utc_date_and_time, hash_prefix8, history_relative_path,
    is_supported_image_extension, is_supported_text_extension, parse_history_relative_path,
    parse_pinned_filename, write_image_history_clip, write_text_history_clip, ClipOrigin,
    ClipWriteOutcome, ParsedHistoryFilename, ParsedPinnedFilename, SidecarOption, WriteClipOptions,
    WrittenClip, HASH_PREFIX_LEN,
};
pub use config::{
    ConfigLoadResult, ConfigWarning, DisplayConfig, HistoryConfig, SyncConfig,
    CURRENT_CONFIG_SCHEMA,
};
pub use error::FoldclipError;
pub use image_meta::{inspect_image, ImageFormat, ImageMetadata};
pub use model::{
    ClipKind, ClipSummary, ClipZone, FoldGroup, SidecarMetadata, Snippet, SnippetGroup,
    SnippetSummary, SyncFolderStats,
};
pub use sidecar::{is_sidecar_path, read_sidecar, sidecar_path_for, write_sidecar, SIDECAR_SUFFIX};
pub use sync_folder::{
    atomic_write, is_syncthing_conflict, should_ignore_path, SyncFolder,
    DEFAULT_SYNC_FOLDER_GITIGNORE,
};
