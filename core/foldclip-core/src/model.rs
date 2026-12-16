//! Shared domain models for `Clip`, `Sidecar`, `Snippet`, `Snippet Group`, and `Fold Group`.

use serde::{Deserialize, Serialize};

/// Content type of a stored `Clip`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipKind {
    /// UTF-8 plain text clip.
    Text,
    /// Binary image clip (PNG, JPEG, WebP, or GIF).
    Image,
    /// Local-only file reference clip (`Local Cache` only, never synced).
    File,
}

/// Storage zone inside the `Sync Folder`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipZone {
    /// Rolling history under `history/`, subject to retention GC.
    History,
    /// Pinned items under `pinned/`, exempt from retention GC.
    Pinned,
}

/// Lightweight summary returned by list and search queries to respect the memory budget.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipSummary {
    /// Stable identifier within the local cache.
    pub id: String,
    /// Whether this clip resides in `history/` or `pinned/`.
    pub zone: ClipZone,
    /// Text or image payload kind.
    pub kind: ClipKind,
    /// Full BLAKE3 hex digest of the payload.
    pub hash: String,
    /// UTC creation timestamp in milliseconds since the Unix epoch.
    pub created_at_ms: i64,
    /// Short truncated preview text for list display; empty for images without alt text.
    pub preview_text: String,
    /// Original payload size in bytes on disk.
    pub byte_size: u64,
    /// Path relative to the `Sync Folder` root (POSIX-style `/` separators).
    pub relative_path: String,
    /// Optional source application bundle ID or Android package name.
    pub source_app: Option<String>,
    /// Optional human-readable source application name.
    pub source_app_name: Option<String>,
    /// Optional originating device name.
    pub device: Option<String>,
    /// Image width in pixels when `kind == ClipKind::Image`.
    pub image_width: Option<u32>,
    /// Image height in pixels when `kind == ClipKind::Image`.
    pub image_height: Option<u32>,
    /// Path relative to the `Local Cache` directory for the cached WebP thumbnail
    /// (`thumbnails/<hash>.webp`), present only for image clips. The file may not exist until
    /// the background thumbnail queue finishes.
    pub thumbnail_path: Option<String>,
    /// Number of referenced local paths when `kind == ClipKind::File`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_count: Option<u32>,
    /// First referenced local file path when `kind == ClipKind::File`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_file_path: Option<String>,
}

/// Optional `*.meta.toml` sidecar metadata paired with a `Clip`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidecarMetadata {
    /// Sidecar schema version (currently `1`).
    pub schema: u32,
    /// UTC creation timestamp in milliseconds since the Unix epoch.
    pub created_at_ms: i64,
    /// Optional source application bundle ID or Android package name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_app: Option<String>,
    /// Optional human-readable source application name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_app_name: Option<String>,
    /// Optional originating device name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
}

impl SidecarMetadata {
    /// Current sidecar schema version.
    pub const CURRENT_SCHEMA: u32 = 1;
}

/// Top-level grouping under `snippets/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetGroup {
    /// Stable group identifier (relative directory path, or virtual ID for uncategorized).
    pub id: String,
    /// Display name (from `_folder.toml` or directory name).
    pub name: String,
    /// Relative directory path under `snippets/` (empty for the virtual uncategorized group).
    pub dir_name: String,
    /// Ascending sort order.
    pub order: i32,
    /// Whether this group is active in the snippet panel.
    pub enabled: bool,
    /// Number of snippets belonging to this group.
    pub snippet_count: usize,
}

/// Lightweight summary of a `Snippet` for list and search views.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetSummary {
    /// Stable identifier derived from the snippet's relative path.
    pub id: String,
    /// Identifier of the owning `SnippetGroup`.
    pub group_id: String,
    /// Display name of the owning `SnippetGroup`.
    pub group_name: String,
    /// Snippet title resolved from whitelisted frontmatter or filename.
    pub title: String,
    /// Ascending sort order within the group.
    pub order: i32,
    /// Whether this snippet is active.
    pub enabled: bool,
    /// Path relative to the `Sync Folder` root.
    pub relative_path: String,
    /// Whether this entry comes from a Syncthing conflict file (`*.sync-conflict-*`).
    pub has_conflict: bool,
}

/// Full `Snippet` including its static plain-text paste body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snippet {
    /// Summary metadata for the snippet.
    pub summary: SnippetSummary,
    /// Exact static paste body with whitelisted frontmatter stripped (if applicable).
    pub body: String,
}

/// Collapsed history segment beyond the directly visible top items (e.g. `11–20`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoldGroup {
    /// Zero-based group index (`0` is the first folded range after visible items).
    pub index: usize,
    /// One-based inclusive starting rank (e.g. `11`).
    pub start_rank: usize,
    /// One-based inclusive ending rank (e.g. `20`).
    pub end_rank: usize,
    /// Actual item count contained in this folded segment.
    pub count: usize,
}

/// Aggregate storage statistics for a `Sync Folder`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncFolderStats {
    /// Number of indexed `History Clip` items.
    pub history_count: usize,
    /// Number of indexed `Pinned Clip` items.
    pub pinned_count: usize,
    /// Number of active and inactive `Snippet Group` directories.
    pub snippet_group_count: usize,
    /// Total number of `Snippet` files.
    pub snippet_count: usize,
    /// Total size of tracked files inside the `Sync Folder` in bytes.
    pub total_bytes: u64,
}
