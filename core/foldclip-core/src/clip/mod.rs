//! UTC clip path naming, streaming BLAKE3 hashing, deduplication, and `History Clip` / `Pinned Clip`
//! disk operations.

mod delete;
mod naming;
mod payload;
mod pin;
mod promote;
mod write;

pub use delete::delete_clip;
pub(crate) use naming::{
    blake3_file_hex, current_utc_millis, is_ignorable_sync_entry, is_supported_clip_extension,
    to_posix_relative_path,
};
pub use naming::{
    blake3_hex, format_utc_date_and_time, hash_prefix8, history_relative_path,
    is_supported_image_extension, is_supported_text_extension, parse_history_relative_path,
    parse_pinned_filename, parse_pinned_relative_path, pinned_relative_path,
};
pub use payload::{load_clip_image, load_clip_text};
pub use pin::{pin_clip, unpin_clip};
pub use promote::{promote_history_clip, promote_history_clip_at};
pub(crate) use write::{check_payload_size, write_verified_clip_bytes};
pub use write::{write_image_history_clip, write_text_history_clip};

use crate::model::{ClipKind, ClipZone};

/// Number of lowercase hexadecimal characters used in clip filenames.
pub const HASH_PREFIX_LEN: usize = 8;

pub(crate) const BYTES_PER_MIB: u64 = 1024 * 1024;
pub(crate) const HASH_READ_BUFFER_SIZE: usize = 64 * 1024;

/// Source application and device context recorded in an optional `Sidecar`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClipOrigin {
    /// Source application bundle ID or Android package name.
    pub source_app: Option<String>,
    /// Human-readable source application name.
    pub source_app_name: Option<String>,
    /// Originating device name.
    pub device: Option<String>,
}

impl ClipOrigin {
    /// Returns `true` when no origin metadata fields contain non-whitespace characters.
    pub fn is_empty(&self) -> bool {
        non_empty_trimmed(self.source_app.as_deref()).is_none()
            && non_empty_trimmed(self.source_app_name.as_deref()).is_none()
            && non_empty_trimmed(self.device.as_deref()).is_none()
    }
}

pub(crate) fn non_empty_trimmed(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// Controls whether a `Sidecar` (`.meta.toml`) file is persisted alongside a `Clip`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum SidecarOption {
    /// Do not write a `.meta.toml` sidecar file.
    #[default]
    Disabled,
    /// Write a `.meta.toml` sidecar file when the origin contains at least one field.
    Enabled(ClipOrigin),
}

/// Options for writing a `History Clip`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WriteClipOptions {
    /// Explicit UTC creation timestamp in milliseconds since Unix epoch (`None` uses current time).
    pub created_at_ms: Option<i64>,
    /// Whether and what `Sidecar` metadata to write alongside the clip.
    pub sidecar: SidecarOption,
}

/// Metadata describing a newly persisted `History Clip`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WrittenClip {
    /// Path relative to the `Sync Folder` root (POSIX `/` separators).
    pub relative_path: String,
    /// Optional relative path of the written `.meta.toml` `Sidecar`.
    pub sidecar_relative_path: Option<String>,
    /// Text or image payload kind.
    pub kind: ClipKind,
    /// Full 64-character lowercase BLAKE3 hex digest.
    pub hash: String,
    /// UTC creation timestamp in milliseconds since the Unix epoch.
    pub created_at_ms: i64,
    /// Payload size in bytes on disk.
    pub byte_size: u64,
    /// Image width in pixels when `kind == ClipKind::Image`.
    pub image_width: Option<u32>,
    /// Image height in pixels when `kind == ClipKind::Image`.
    pub image_height: Option<u32>,
    /// Relative paths of older duplicate `History Clip` files removed after verification.
    pub replaced_paths: Vec<String>,
}

/// Result of attempting to write a `History Clip` with deduplication.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ClipWriteOutcome {
    /// The clip was written (and verified) into `history/`.
    Written(WrittenClip),
    /// An identical payload already exists in `pinned/`; writing was skipped.
    SkippedPinned {
        /// Relative path of the existing `Pinned Clip` (POSIX `/` separators).
        existing_relative_path: String,
        /// Full 64-character lowercase BLAKE3 hex digest.
        hash: String,
    },
}

/// Result of atomically moving a `Clip` (and optional `Sidecar`) between `history/` and `pinned/`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MovedClip {
    /// Original path relative to the `Sync Folder` root (POSIX `/` separators).
    pub from_relative_path: String,
    /// Destination path relative to the `Sync Folder` root (POSIX `/` separators).
    pub to_relative_path: String,
    /// Original relative path of the paired `.meta.toml` `Sidecar`, if one existed.
    pub from_sidecar_relative_path: Option<String>,
    /// Destination relative path of the moved `.meta.toml` `Sidecar`, if one existed.
    pub to_sidecar_relative_path: Option<String>,
    /// Destination storage zone (`ClipZone::Pinned` or `ClipZone::History`).
    pub zone: ClipZone,
    /// Text or image payload kind.
    pub kind: ClipKind,
    /// Full 64-character lowercase BLAKE3 hex digest.
    pub hash: String,
    /// UTC creation timestamp in milliseconds since the Unix epoch.
    pub created_at_ms: i64,
    /// Payload size in bytes on disk.
    pub byte_size: u64,
}

/// Reason [`promote_history_clip`] skipped modifying a `Clip` on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PromoteSkipReason {
    /// Target is a `Pinned Clip` under `pinned/` and is left untouched.
    Pinned,
    /// Target is a manually placed file without a standard `history/` timestamp filename.
    NonStandardFilename,
    /// Target already resides at the exact destination path for the requested timestamp.
    AlreadyCurrent,
}

/// Result of attempting to promote a `History Clip` to a newer UTC timestamp.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PromoteClipOutcome {
    /// The standard `History Clip` (and optional `Sidecar`) was moved to the newer timestamp path.
    Promoted(MovedClip),
    /// The file was left untouched on disk without error.
    Skipped {
        /// Path relative to the `Sync Folder` root (POSIX `/` separators).
        relative_path: String,
        /// Why the file was skipped.
        reason: PromoteSkipReason,
    },
}

/// Components parsed from a standard `history/YYYY-MM-DD/<HHMMSSmmm>_<hash8>.<ext>` path.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ParsedHistoryFilename {
    /// UTC timestamp in milliseconds since the Unix epoch.
    pub created_at_ms: i64,
    /// 8-character lowercase BLAKE3 hex prefix.
    pub hash8: String,
    /// File extension without leading dot.
    pub extension: String,
}

/// Components parsed from a standard `<YYYYMMDDTHHMMSSmmmZ>_<hash8>.<ext>` filename.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ParsedPinnedFilename {
    /// UTC timestamp in milliseconds since the Unix epoch.
    pub created_at_ms: i64,
    /// 8-character lowercase BLAKE3 hex prefix.
    pub hash8: String,
    /// File extension without leading dot.
    pub extension: String,
}

pub(super) struct ClipPayload<'a> {
    pub(super) kind: ClipKind,
    pub(super) bytes: &'a [u8],
    pub(super) extension: &'a str,
    pub(super) image_width: Option<u32>,
    pub(super) image_height: Option<u32>,
}
