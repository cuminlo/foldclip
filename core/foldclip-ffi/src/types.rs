//! Foreign-facing mirror of the `foldclip-core` domain types.
//!
//! `foldclip-core` deliberately stays free of FFI derives, so every type crossing the boundary is
//! mirrored here with identical names and a `From` conversion in each direction it travels.

use std::path::Path;

use foldclip_core as fc;

/// Narrows a `usize` count to the `u32` UniFFI carries, saturating instead of wrapping.
fn narrow(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// Widens a `u32` coming from foreign code to `usize` without allocation.
pub(crate) fn widen(value: u32) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}

/// Whether a clip is text, an image, or a local-only file reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum ClipKind {
    /// UTF-8 text stored as `history/**/*.txt` or `pinned/*.txt`.
    Text,
    /// PNG / JPEG / WebP / GIF bytes.
    Image,
    /// Local-only file reference stored exclusively in `Local Cache`.
    File,
}
impl std::fmt::Display for ClipKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Text => "text",
            Self::Image => "image",
            Self::File => "file",
        })
    }
}

impl From<fc::ClipKind> for ClipKind {
    fn from(kind: fc::ClipKind) -> Self {
        match kind {
            fc::ClipKind::Text => Self::Text,
            fc::ClipKind::Image => Self::Image,
            fc::ClipKind::File => Self::File,
        }
    }
}

/// Top-level folder a clip lives in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum ClipZone {
    /// `history/` — auto-collected, garbage-collected clips.
    History,
    /// `pinned/` — user-pinned clips exempt from GC.
    Pinned,
}

impl From<fc::ClipZone> for ClipZone {
    fn from(zone: fc::ClipZone) -> Self {
        match zone {
            fc::ClipZone::History => Self::History,
            fc::ClipZone::Pinned => Self::Pinned,
        }
    }
}

impl From<ClipZone> for fc::ClipZone {
    fn from(zone: ClipZone) -> Self {
        match zone {
            ClipZone::History => Self::History,
            ClipZone::Pinned => Self::Pinned,
        }
    }
}

/// Lightweight list row for a clip (`Local Cache` summary; full payloads load on demand).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ClipSummary {
    /// Stable cache id of the clip.
    pub id: String,
    /// `History` or `Pinned`.
    pub zone: ClipZone,
    /// Text or image.
    pub kind: ClipKind,
    /// BLAKE3 hex digest of the payload.
    pub hash: String,
    /// Creation time, UTC milliseconds since the Unix epoch.
    pub created_at_ms: i64,
    /// Short preview for list rows (truncated for large text; empty for images).
    pub preview_text: String,
    /// Payload size in bytes.
    pub byte_size: u64,
    /// Path relative to the `Sync Folder` root (POSIX `/` separators).
    pub relative_path: String,
    /// Bundle id / package name of the source app, if a `Sidecar` recorded one.
    pub source_app: Option<String>,
    /// Human-readable source app name, if a `Sidecar` recorded one.
    pub source_app_name: Option<String>,
    /// Device name that captured the clip, if a `Sidecar` recorded one.
    pub device: Option<String>,
    /// Pixel width for images.
    pub image_width: Option<u32>,
    /// Pixel height for images.
    pub image_height: Option<u32>,
    /// Absolute path of the cached thumbnail for image clips.
    pub thumbnail_path: Option<String>,
    /// Number of referenced local paths when `kind == ClipKind::File`.
    pub file_count: Option<u32>,
    /// First referenced local file path when `kind == ClipKind::File`.
    pub first_file_path: Option<String>,
}

impl ClipSummary {
    pub(crate) fn from_core(summary: fc::ClipSummary, cache_dir: &Path) -> Self {
        let thumbnail_path = summary
            .thumbnail_path
            .map(|relative| cache_dir.join(relative).to_string_lossy().into_owned());
        Self {
            id: summary.id,
            zone: ClipZone::from(summary.zone),
            kind: ClipKind::from(summary.kind),
            hash: summary.hash,
            created_at_ms: summary.created_at_ms,
            preview_text: summary.preview_text,
            byte_size: summary.byte_size,
            relative_path: summary.relative_path,
            source_app: summary.source_app,
            source_app_name: summary.source_app_name,
            device: summary.device,
            image_width: summary.image_width,
            image_height: summary.image_height,
            thumbnail_path,
            file_count: summary.file_count,
            first_file_path: summary.first_file_path,
        }
    }
}

/// One collapsed group of older `History Clip` rows.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FoldGroup {
    /// Zero-based index to pass to `CoreEngine::fold_group_clips`.
    pub index: u32,
    /// Rank of the first clip in the group (0 = newest).
    pub start_rank: u32,
    /// Rank of the last clip in the group, inclusive.
    pub end_rank: u32,
    /// Number of clips in the group.
    pub count: u32,
}

impl From<fc::FoldGroup> for FoldGroup {
    fn from(group: fc::FoldGroup) -> Self {
        Self {
            index: narrow(group.index),
            start_rank: narrow(group.start_rank),
            end_rank: narrow(group.end_rank),
            count: narrow(group.count),
        }
    }
}

/// Result of `CoreEngine::history_overview`: pinned clips, visible history and fold groups.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct HistoryOverview {
    /// All `Pinned Clip` rows, newest first.
    pub pinned: Vec<ClipSummary>,
    /// The newest `display.default_visible_history` history rows.
    pub visible_history: Vec<ClipSummary>,
    /// Groups covering the remaining history rows.
    pub fold_groups: Vec<FoldGroup>,
    /// Total number of `History Clip` rows in the cache.
    pub total_history_count: u32,
}

impl HistoryOverview {
    pub(crate) fn from_core(overview: fc::HistoryOverview, cache_dir: &Path) -> Self {
        Self {
            pinned: overview
                .pinned
                .into_iter()
                .map(|summary| ClipSummary::from_core(summary, cache_dir))
                .collect(),
            visible_history: overview
                .visible_history
                .into_iter()
                .map(|summary| ClipSummary::from_core(summary, cache_dir))
                .collect(),
            fold_groups: overview
                .fold_groups
                .into_iter()
                .map(FoldGroup::from)
                .collect(),
            total_history_count: narrow(overview.total_history_count),
        }
    }
}

/// Which sections `CoreEngine::search` looks in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum SearchScope {
    /// `History Clip` and `Pinned Clip` entries only.
    ClipsOnly,
    /// Clips plus enabled snippets.
    ClipsAndSnippets,
    /// Enabled snippets only.
    SnippetsOnly,
}

impl From<SearchScope> for fc::SearchScope {
    fn from(scope: SearchScope) -> Self {
        match scope {
            SearchScope::ClipsOnly => Self::ClipsOnly,
            SearchScope::ClipsAndSnippets => Self::ClipsAndSnippets,
            SearchScope::SnippetsOnly => Self::SnippetsOnly,
        }
    }
}

/// Lightweight list row for a snippet (no body).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SnippetSummary {
    /// Stable id derived from the snippet path.
    pub id: String,
    /// Id of the owning snippet group.
    pub group_id: String,
    /// Display name of the owning snippet group.
    pub group_name: String,
    /// Snippet title.
    pub title: String,
    /// Explicit sort order (`i32::MAX` when unset).
    pub order: i32,
    /// Whether the snippet participates in expansion and search.
    pub enabled: bool,
    /// Path relative to the `Sync Folder` root (POSIX `/` separators).
    pub relative_path: String,
    /// Whether a Syncthing conflict copy exists for this snippet.
    pub has_conflict: bool,
}

impl From<fc::SnippetSummary> for SnippetSummary {
    fn from(summary: fc::SnippetSummary) -> Self {
        Self {
            id: summary.id,
            group_id: summary.group_id,
            group_name: summary.group_name,
            title: summary.title,
            order: summary.order,
            enabled: summary.enabled,
            relative_path: summary.relative_path,
            has_conflict: summary.has_conflict,
        }
    }
}

/// A snippet with its body.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Snippet {
    /// List-row metadata.
    pub summary: SnippetSummary,
    /// Full snippet body text.
    pub body: String,
}

impl From<fc::Snippet> for Snippet {
    fn from(snippet: fc::Snippet) -> Self {
        Self {
            summary: SnippetSummary::from(snippet.summary),
            body: snippet.body,
        }
    }
}

/// A snippet group (`snippets/<dir_name>/`).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SnippetGroup {
    /// Stable group id (`__uncategorized__` for the default group).
    pub id: String,
    /// Display name.
    pub name: String,
    /// Directory name under `snippets/`.
    pub dir_name: String,
    /// Explicit sort order.
    pub order: i32,
    /// Whether the group's snippets participate in expansion and search.
    pub enabled: bool,
    /// Number of snippets in the group.
    pub snippet_count: u32,
}

impl From<fc::SnippetGroup> for SnippetGroup {
    fn from(group: fc::SnippetGroup) -> Self {
        Self {
            id: group.id,
            name: group.name,
            dir_name: group.dir_name,
            order: group.order,
            enabled: group.enabled,
            snippet_count: narrow(group.snippet_count),
        }
    }
}

/// Result of `CoreEngine::search`.
#[derive(Debug, Clone, PartialEq, Eq, Default, uniffi::Record)]
pub struct SearchResults {
    /// Matching clips, best first.
    pub clips: Vec<ClipSummary>,
    /// Matching snippets, best first.
    pub snippets: Vec<SnippetSummary>,
}

impl SearchResults {
    pub(crate) fn from_core(results: fc::SearchResults, cache_dir: &Path) -> Self {
        Self {
            clips: results
                .clips
                .into_iter()
                .map(|summary| ClipSummary::from_core(summary, cache_dir))
                .collect(),
            snippets: results
                .snippets
                .into_iter()
                .map(SnippetSummary::from)
                .collect(),
        }
    }
}

/// Counts and size of the indexed `Sync Folder`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, uniffi::Record)]
pub struct SyncFolderStats {
    /// Number of `History Clip` rows.
    pub history_count: u32,
    /// Number of `Pinned Clip` rows.
    pub pinned_count: u32,
    /// Number of snippet groups.
    pub snippet_group_count: u32,
    /// Number of snippets.
    pub snippet_count: u32,
    /// Total payload bytes across all clips.
    pub total_bytes: u64,
}

impl From<fc::SyncFolderStats> for SyncFolderStats {
    fn from(stats: fc::SyncFolderStats) -> Self {
        Self {
            history_count: narrow(stats.history_count),
            pinned_count: narrow(stats.pinned_count),
            snippet_group_count: narrow(stats.snippet_group_count),
            snippet_count: narrow(stats.snippet_count),
            total_bytes: stats.total_bytes,
        }
    }
}

/// Counts reported by `CoreEngine::run_gc`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, uniffi::Record)]
pub struct GcReport {
    /// Expired or over-limit `History Clip` files removed.
    pub clips_removed: u32,
    /// Paired or orphaned `Sidecar` files removed.
    pub sidecars_removed: u32,
    /// Syncthing conflict copies (`*.sync-conflict-*`) removed from `history/`.
    pub conflict_copies_removed: u32,
    /// Cached thumbnails removed from the `Local Cache`.
    pub thumbnails_removed: u32,
    /// Emptied `history/YYYY-MM-DD/` directories removed.
    pub empty_date_dirs_removed: u32,
}

impl From<fc::GcReport> for GcReport {
    fn from(report: fc::GcReport) -> Self {
        Self {
            clips_removed: narrow(report.clips_removed),
            sidecars_removed: narrow(report.sidecars_removed),
            conflict_copies_removed: narrow(report.conflict_copies_removed),
            thumbnails_removed: narrow(report.thumbnails_removed),
            empty_date_dirs_removed: narrow(report.empty_date_dirs_removed),
        }
    }
}

/// Counts reported by `CoreEngine::clear_history`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, uniffi::Record)]
pub struct ClearHistoryReport {
    /// `History Clip` files removed from `history/`.
    pub clips_removed: u32,
    /// Paired or orphaned `Sidecar` files removed from `history/`.
    pub sidecars_removed: u32,
    /// Syncthing conflict copies (`*.sync-conflict-*`) removed from `history/`.
    pub conflict_copies_removed: u32,
    /// Cached thumbnails removed from the `Local Cache`.
    pub thumbnails_removed: u32,
    /// Emptied `history/` subdirectories removed.
    pub empty_date_dirs_removed: u32,
}

impl From<fc::ClearHistoryReport> for ClearHistoryReport {
    fn from(report: fc::ClearHistoryReport) -> Self {
        Self {
            clips_removed: narrow(report.clips_removed),
            sidecars_removed: narrow(report.sidecars_removed),
            conflict_copies_removed: narrow(report.conflict_copies_removed),
            thumbnails_removed: narrow(report.thumbnails_removed),
            empty_date_dirs_removed: narrow(report.empty_date_dirs_removed),
        }
    }
}

/// Provenance recorded in a `Sidecar` next to a clip.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct ClipOrigin {
    /// Bundle id / package name of the source app.
    pub source_app: Option<String>,
    /// Human-readable source app name.
    pub source_app_name: Option<String>,
    /// Device name that captured the clip.
    pub device: Option<String>,
}

impl From<ClipOrigin> for fc::ClipOrigin {
    fn from(origin: ClipOrigin) -> Self {
        Self {
            source_app: origin.source_app,
            source_app_name: origin.source_app_name,
            device: origin.device,
        }
    }
}

/// Whether a written clip gets a `Sidecar`.
#[derive(Debug, Clone, PartialEq, Eq, Default, uniffi::Enum)]
pub enum SidecarOption {
    /// No `Sidecar`.
    #[default]
    Disabled,
    /// Write a `Sidecar` with the given provenance.
    Enabled(ClipOrigin),
}

impl From<SidecarOption> for fc::SidecarOption {
    fn from(option: SidecarOption) -> Self {
        match option {
            SidecarOption::Disabled => Self::Disabled,
            SidecarOption::Enabled(origin) => Self::Enabled(origin.into()),
        }
    }
}

/// Options for `CoreEngine::write_text_clip` / `write_image_clip`.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct WriteClipOptions {
    /// Explicit creation time (UTC ms); `None` uses the current time.
    pub created_at_ms: Option<i64>,
    /// `Sidecar` provenance for the new clip.
    pub sidecar: SidecarOption,
}

impl From<WriteClipOptions> for fc::WriteClipOptions {
    fn from(options: WriteClipOptions) -> Self {
        Self {
            created_at_ms: options.created_at_ms,
            sidecar: options.sidecar.into(),
        }
    }
}

/// A clip that was written to the `Sync Folder`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct WrittenClip {
    /// Path relative to the `Sync Folder` root (POSIX `/` separators).
    pub relative_path: String,
    /// `Sidecar` path when one was written.
    pub sidecar_relative_path: Option<String>,
    /// Text or image.
    pub kind: ClipKind,
    /// BLAKE3 hex digest of the payload.
    pub hash: String,
    /// Creation time, UTC milliseconds since the Unix epoch.
    pub created_at_ms: i64,
    /// Payload size in bytes.
    pub byte_size: u64,
    /// Pixel width for images.
    pub image_width: Option<u32>,
    /// Pixel height for images.
    pub image_height: Option<u32>,
    /// Older duplicate paths that were replaced by this write.
    pub replaced_paths: Vec<String>,
}

impl From<fc::WrittenClip> for WrittenClip {
    fn from(written: fc::WrittenClip) -> Self {
        Self {
            relative_path: written.relative_path,
            sidecar_relative_path: written.sidecar_relative_path,
            kind: ClipKind::from(written.kind),
            hash: written.hash,
            created_at_ms: written.created_at_ms,
            byte_size: written.byte_size,
            image_width: written.image_width,
            image_height: written.image_height,
            replaced_paths: written.replaced_paths,
        }
    }
}

/// Result of a clip write.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ClipWriteOutcome {
    /// A new file was written.
    Written(WrittenClip),
    /// An identical `Pinned Clip` exists; nothing was written.
    SkippedPinned {
        /// Path of the matching pinned clip.
        existing_relative_path: String,
        /// Shared BLAKE3 hex digest.
        hash: String,
    },
}

impl From<fc::ClipWriteOutcome> for ClipWriteOutcome {
    fn from(outcome: fc::ClipWriteOutcome) -> Self {
        match outcome {
            fc::ClipWriteOutcome::Written(written) => Self::Written(written.into()),
            fc::ClipWriteOutcome::SkippedPinned {
                existing_relative_path,
                hash,
            } => Self::SkippedPinned {
                existing_relative_path,
                hash,
            },
        }
    }
}

/// A clip moved between `history/` and `pinned/` by `pin_clip` / `unpin_clip`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MovedClip {
    /// Source path relative to the `Sync Folder` root (POSIX `/` separators).
    pub from_relative_path: String,
    /// Destination path relative to the `Sync Folder` root (POSIX `/` separators).
    pub to_relative_path: String,
    /// Source `Sidecar` path when one existed.
    pub from_sidecar_relative_path: Option<String>,
    /// Destination `Sidecar` path when one was moved.
    pub to_sidecar_relative_path: Option<String>,
    /// Zone the clip now lives in.
    pub zone: ClipZone,
    /// Text or image.
    pub kind: ClipKind,
    /// BLAKE3 hex digest of the payload.
    pub hash: String,
    /// Creation time, UTC milliseconds since the Unix epoch.
    pub created_at_ms: i64,
    /// Payload size in bytes.
    pub byte_size: u64,
}

impl From<fc::MovedClip> for MovedClip {
    fn from(moved: fc::MovedClip) -> Self {
        Self {
            from_relative_path: moved.from_relative_path,
            to_relative_path: moved.to_relative_path,
            from_sidecar_relative_path: moved.from_sidecar_relative_path,
            to_sidecar_relative_path: moved.to_sidecar_relative_path,
            zone: ClipZone::from(moved.zone),
            kind: ClipKind::from(moved.kind),
            hash: moved.hash,
            created_at_ms: moved.created_at_ms,
            byte_size: moved.byte_size,
        }
    }
}

/// Why `CoreEngine::promote_history_clip` left a clip untouched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum PromoteSkipReason {
    /// Target is a `Pinned Clip` under `pinned/` and is left untouched.
    Pinned,
    /// Target is a manually placed file without a standard `history/` timestamp filename.
    NonStandardFilename,
    /// Target already resides at the exact destination path for the current timestamp.
    AlreadyCurrent,
}

impl From<fc::PromoteSkipReason> for PromoteSkipReason {
    fn from(reason: fc::PromoteSkipReason) -> Self {
        match reason {
            fc::PromoteSkipReason::Pinned => Self::Pinned,
            fc::PromoteSkipReason::NonStandardFilename => Self::NonStandardFilename,
            fc::PromoteSkipReason::AlreadyCurrent => Self::AlreadyCurrent,
        }
    }
}

/// Result of `CoreEngine::promote_history_clip`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum PromoteClipOutcome {
    /// Standard `History Clip` (and optional `Sidecar`) was moved to the current UTC timestamp path.
    Promoted(MovedClip),
    /// Clip was left untouched without error.
    Skipped {
        /// Path relative to the `Sync Folder` root (POSIX `/` separators).
        relative_path: String,
        /// Reason the clip was skipped.
        reason: PromoteSkipReason,
    },
}

impl From<fc::PromoteClipOutcome> for PromoteClipOutcome {
    fn from(outcome: fc::PromoteClipOutcome) -> Self {
        match outcome {
            fc::PromoteClipOutcome::Promoted(moved) => Self::Promoted(moved.into()),
            fc::PromoteClipOutcome::Skipped {
                relative_path,
                reason,
            } => Self::Skipped {
                relative_path,
                reason: reason.into(),
            },
        }
    }
}

/// How an update request treats an explicit sort order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, uniffi::Enum)]
pub enum OrderUpdate {
    /// Leave the stored order untouched.
    #[default]
    Keep,
    /// Remove the explicit order (sort by title).
    Clear,
    /// Set the explicit order.
    Set(i32),
}

impl From<OrderUpdate> for fc::OrderUpdate {
    fn from(update: OrderUpdate) -> Self {
        match update {
            OrderUpdate::Keep => Self::Keep,
            OrderUpdate::Clear => Self::Clear,
            OrderUpdate::Set(order) => Self::Set(order),
        }
    }
}

/// Request for `CoreEngine::move_snippet`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SnippetMove {
    /// Owning group id.
    pub group_id: String,
    /// Snippet path relative to the `Sync Folder` root.
    pub relative_path: String,
    /// Current zero-based index in core display order.
    pub from_index: u32,
    /// Destination zero-based index in the same group.
    pub to_index: u32,
}

impl From<SnippetMove> for fc::SnippetMove {
    fn from(request: SnippetMove) -> Self {
        Self {
            group_id: request.group_id,
            relative_path: request.relative_path,
            from_index: widen(request.from_index),
            to_index: widen(request.to_index),
        }
    }
}

/// Request for `CoreEngine::move_snippet_group`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SnippetGroupMove {
    /// Group id of the moved group.
    pub group_id: String,
    /// Current zero-based index in core display order.
    pub from_index: u32,
    /// Destination zero-based index among reorderable groups.
    pub to_index: u32,
}

impl From<SnippetGroupMove> for fc::SnippetGroupMove {
    fn from(request: SnippetGroupMove) -> Self {
        Self {
            group_id: request.group_id,
            from_index: widen(request.from_index),
            to_index: widen(request.to_index),
        }
    }
}

/// Request for `CoreEngine::create_snippet_group`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CreateSnippetGroupRequest {
    /// Display name; also seeds the directory name.
    pub name: String,
    /// Explicit sort order.
    pub order: Option<i32>,
    /// Whether the group starts enabled.
    pub enabled: bool,
}

impl From<CreateSnippetGroupRequest> for fc::CreateSnippetGroupRequest {
    fn from(request: CreateSnippetGroupRequest) -> Self {
        Self {
            name: request.name,
            order: request.order,
            enabled: request.enabled,
        }
    }
}

/// Request for `CoreEngine::update_snippet_group`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct UpdateSnippetGroupRequest {
    /// New display name, if changing.
    pub name: Option<String>,
    /// How to treat the explicit sort order.
    pub order: OrderUpdate,
    /// New enabled flag, if changing.
    pub enabled: Option<bool>,
}

impl From<UpdateSnippetGroupRequest> for fc::UpdateSnippetGroupRequest {
    fn from(request: UpdateSnippetGroupRequest) -> Self {
        Self {
            name: request.name,
            order: request.order.into(),
            enabled: request.enabled,
        }
    }
}

/// Request for `CoreEngine::create_snippet`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CreateSnippetRequest {
    /// Owning group id.
    pub group_id: String,
    /// Snippet title.
    pub title: String,
    /// Snippet body text.
    pub body: String,
    /// Explicit sort order.
    pub order: Option<i32>,
    /// Whether the snippet starts enabled.
    pub enabled: bool,
}

impl From<CreateSnippetRequest> for fc::CreateSnippetRequest {
    fn from(request: CreateSnippetRequest) -> Self {
        Self {
            group_id: request.group_id,
            title: request.title,
            body: request.body,
            order: request.order,
            enabled: request.enabled,
        }
    }
}

/// Request for `CoreEngine::update_snippet`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct UpdateSnippetRequest {
    /// New title, if changing.
    pub title: Option<String>,
    /// New body, if changing.
    pub body: Option<String>,
    /// How to treat the explicit sort order.
    pub order: OrderUpdate,
    /// New enabled flag, if changing.
    pub enabled: Option<bool>,
}

impl From<UpdateSnippetRequest> for fc::UpdateSnippetRequest {
    fn from(request: UpdateSnippetRequest) -> Self {
        Self {
            title: request.title,
            body: request.body,
            order: request.order.into(),
            enabled: request.enabled,
        }
    }
}

/// State change dispatched to [`crate::CoreEventListener`] after the `Local Cache` was updated.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum CoreEvent {
    /// `History Clip` rows were added, updated, or removed.
    HistoryChanged {
        /// Number of newly indexed rows.
        added: u32,
        /// Number of re-indexed rows.
        updated: u32,
        /// Number of removed rows.
        removed: u32,
    },
    /// `Pinned Clip` rows were added, updated, or removed.
    PinnedChanged {
        /// Number of newly indexed rows.
        added: u32,
        /// Number of re-indexed rows.
        updated: u32,
        /// Number of removed rows.
        removed: u32,
    },
    /// `Snippet` rows were added, updated, or removed.
    SnippetsChanged {
        /// Number of newly indexed rows.
        added: u32,
        /// Number of re-indexed rows.
        updated: u32,
        /// Number of removed rows.
        removed: u32,
    },
    /// A Syncthing conflict copy was detected under `snippets/`.
    ConflictDetected {
        /// Path relative to the `Sync Folder` root (POSIX `/` separators).
        relative_path: String,
        /// Human-readable diagnostic.
        message: String,
    },
    /// `config.toml` could not be parsed and defaults were applied.
    ConfigWarning {
        /// Dotted config field path (for example `history.max_items`).
        field: String,
        /// Human-readable description of the fallback.
        message: String,
    },
    /// A newly synced `History Clip` became the newest history item during a runtime `Reconcile`.
    SyncAutoCopyCandidate {
        /// Path relative to the `Sync Folder` root (POSIX `/` separators).
        relative_path: String,
        /// Creation timestamp recorded for the candidate, in Unix milliseconds.
        created_at_ms: i64,
        /// Payload kind (`Text` or `Image`); `File` is never emitted.
        kind: ClipKind,
    },
}

impl From<fc::CoreEvent> for CoreEvent {
    fn from(event: fc::CoreEvent) -> Self {
        match event {
            fc::CoreEvent::HistoryChanged {
                added,
                updated,
                removed,
            } => Self::HistoryChanged {
                added: narrow(added),
                updated: narrow(updated),
                removed: narrow(removed),
            },
            fc::CoreEvent::PinnedChanged {
                added,
                updated,
                removed,
            } => Self::PinnedChanged {
                added: narrow(added),
                updated: narrow(updated),
                removed: narrow(removed),
            },
            fc::CoreEvent::SnippetsChanged {
                added,
                updated,
                removed,
            } => Self::SnippetsChanged {
                added: narrow(added),
                updated: narrow(updated),
                removed: narrow(removed),
            },
            fc::CoreEvent::ConflictDetected {
                relative_path,
                message,
            } => Self::ConflictDetected {
                relative_path,
                message,
            },
            fc::CoreEvent::ConfigWarning { field, message } => {
                Self::ConfigWarning { field, message }
            }
            fc::CoreEvent::SyncAutoCopyCandidate {
                relative_path,
                created_at_ms,
                kind,
            } => Self::SyncAutoCopyCandidate {
                relative_path,
                created_at_ms,
                kind: kind.into(),
            },
        }
    }
}

/// `History Clip` retention and payload size limits (`config.toml` `[history]`).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct HistoryConfig {
    /// Maximum number of `History Clip` files retained (`0` means unlimited).
    pub max_items: u32,
    /// Maximum age in days for `History Clip` retention (`0` means unlimited).
    pub max_age_days: u32,
    /// Maximum allowed image file size in MiB.
    pub max_image_size_mb: u32,
    /// Maximum allowed plain-text file size in MiB.
    pub max_text_size_mb: u32,
    /// Whether pasting an older `History Clip` refreshes its timestamp to the top.
    pub move_to_top_on_paste: bool,
}

impl From<fc::HistoryConfig> for HistoryConfig {
    fn from(config: fc::HistoryConfig) -> Self {
        Self {
            max_items: config.max_items,
            max_age_days: config.max_age_days,
            max_image_size_mb: config.max_image_size_mb,
            max_text_size_mb: config.max_text_size_mb,
            move_to_top_on_paste: config.move_to_top_on_paste,
        }
    }
}

impl From<HistoryConfig> for fc::HistoryConfig {
    fn from(config: HistoryConfig) -> Self {
        Self {
            max_items: config.max_items,
            max_age_days: config.max_age_days,
            max_image_size_mb: config.max_image_size_mb,
            max_text_size_mb: config.max_text_size_mb,
            move_to_top_on_paste: config.move_to_top_on_paste,
        }
    }
}

/// Panel display and `Fold Group` preferences (`config.toml` `[display]`).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DisplayConfig {
    /// Number of visible history clips before the remainder folds into fold groups.
    pub default_visible_history: u32,
    /// Clips per fold group.
    pub fold_group_size: u32,
}

impl From<fc::DisplayConfig> for DisplayConfig {
    fn from(config: fc::DisplayConfig) -> Self {
        Self {
            default_visible_history: config.default_visible_history,
            fold_group_size: config.fold_group_size,
        }
    }
}

impl From<DisplayConfig> for fc::DisplayConfig {
    fn from(config: DisplayConfig) -> Self {
        Self {
            default_visible_history: config.default_visible_history,
            fold_group_size: config.fold_group_size,
        }
    }
}

/// Shared configuration stored at `<Sync Folder>/config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SyncConfig {
    /// Configuration schema version (currently `1`).
    pub schema: u32,
    /// History retention and payload size limits.
    pub history: HistoryConfig,
    /// Panel display and `Fold Group` preferences.
    pub display: DisplayConfig,
}

impl From<fc::SyncConfig> for SyncConfig {
    fn from(config: fc::SyncConfig) -> Self {
        Self {
            schema: config.schema,
            history: config.history.into(),
            display: config.display.into(),
        }
    }
}

impl From<SyncConfig> for fc::SyncConfig {
    fn from(config: SyncConfig) -> Self {
        Self {
            schema: config.schema,
            history: config.history.into(),
            display: config.display.into(),
        }
    }
}

/// A non-fatal `config.toml` fallback warning.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ConfigWarning {
    /// Dotted config field path (for example `history.max_items` or `config.toml`).
    pub field: String,
    /// Human-readable description of the fallback.
    pub message: String,
}

impl From<fc::ConfigWarning> for ConfigWarning {
    fn from(warning: fc::ConfigWarning) -> Self {
        Self {
            field: warning.field,
            message: warning.message,
        }
    }
}

/// Result of reading `<Sync Folder>/config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ConfigSnapshot {
    /// Effective configuration with per-field fallbacks applied.
    pub config: SyncConfig,
    /// Whether `config.toml` existed on disk.
    pub existed: bool,
    /// Warnings generated for missing, invalid or unparseable entries.
    pub warnings: Vec<ConfigWarning>,
}

/// Payload of an externally imported clip passed into `CoreEngine::import_external_batch`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ExternalImportClipPayload {
    /// UTF-8 plain text clip.
    Text(String),
    /// Encoded image clip bytes (PNG / JPEG / WebP / GIF).
    Image(Vec<u8>),
}

impl From<ExternalImportClipPayload> for fc::ExternalImportClipPayload {
    fn from(payload: ExternalImportClipPayload) -> Self {
        match payload {
            ExternalImportClipPayload::Text(text) => Self::Text(text),
            ExternalImportClipPayload::Image(bytes) => Self::Image(bytes),
        }
    }
}

/// One externally imported `History Clip` or `Pinned Clip`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ExternalImportClip {
    /// Target storage zone (`History` or `Pinned`).
    pub zone: ClipZone,
    /// Text or image bytes.
    pub payload: ExternalImportClipPayload,
    /// Original UTC creation timestamp in milliseconds (`None` falls back to current UTC time).
    pub created_at_ms: Option<i64>,
    /// Optional `Sidecar` provenance metadata.
    pub sidecar: SidecarOption,
}

impl From<ExternalImportClip> for fc::ExternalImportClip {
    fn from(clip: ExternalImportClip) -> Self {
        Self {
            zone: clip.zone.into(),
            payload: clip.payload.into(),
            created_at_ms: clip.created_at_ms,
            sidecar: clip.sidecar.into(),
        }
    }
}

/// One externally imported `Snippet` inside a group.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ExternalImportSnippet {
    /// Display title of the snippet.
    pub title: String,
    /// Exact UTF-8 static paste body (leading/trailing whitespace preserved).
    pub body: String,
    /// Optional 1-based display sort order.
    pub order: Option<i32>,
    /// Whether the snippet is enabled.
    pub enabled: bool,
}

impl From<ExternalImportSnippet> for fc::ExternalImportSnippet {
    fn from(snippet: ExternalImportSnippet) -> Self {
        Self {
            title: snippet.title,
            body: snippet.body,
            order: snippet.order,
            enabled: snippet.enabled,
        }
    }
}

/// One externally imported `Snippet Group` containing ordered snippets.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ExternalImportSnippetGroup {
    /// Display name of the snippet group.
    pub name: String,
    /// Optional 1-based display sort order.
    pub order: Option<i32>,
    /// Whether the group is enabled.
    pub enabled: bool,
    /// Ordered snippets belonging to this group.
    pub snippets: Vec<ExternalImportSnippet>,
}

impl From<ExternalImportSnippetGroup> for fc::ExternalImportSnippetGroup {
    fn from(group: ExternalImportSnippetGroup) -> Self {
        Self {
            name: group.name,
            order: group.order,
            enabled: group.enabled,
            snippets: group.snippets.into_iter().map(Into::into).collect(),
        }
    }
}

/// Input batch for `CoreEngine::import_external_batch`.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct ExternalImportRequest {
    /// History and pinned clips to import.
    pub clips: Vec<ExternalImportClip>,
    /// Structured snippet groups to import.
    pub snippet_groups: Vec<ExternalImportSnippetGroup>,
    /// Optional raw Clipy `snippets.xml` document to parse and import.
    pub clipy_snippets_xml: Option<String>,
}

impl ExternalImportRequest {
    /// Creates an empty [`ExternalImportRequest`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl From<ExternalImportRequest> for fc::ExternalImportRequest {
    fn from(request: ExternalImportRequest) -> Self {
        Self {
            clips: request.clips.into_iter().map(Into::into).collect(),
            snippet_groups: request.snippet_groups.into_iter().map(Into::into).collect(),
            clipy_snippets_xml: request.clipy_snippets_xml,
        }
    }
}

/// Counts reported by `CoreEngine::import_external_batch`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, uniffi::Record)]
pub struct ExternalImportReport {
    /// Newly written `History Clip` files.
    pub history_clips_imported: u32,
    /// Newly written `Pinned Clip` files.
    pub pinned_clips_imported: u32,
    /// Clips skipped because an identical BLAKE3 hash already existed.
    pub clips_deduplicated: u32,
    /// Clips skipped due to oversized payloads, invalid images, or invalid timestamps.
    pub clips_skipped: u32,
    /// Newly created `Snippet Group` directories.
    pub snippet_groups_created: u32,
    /// Existing same-named `Snippet Group` directories merged into.
    pub snippet_groups_merged: u32,
    /// Newly written `Snippet` files.
    pub snippets_imported: u32,
    /// Snippets skipped because an identical title and body already existed in the target group.
    pub snippets_deduplicated: u32,
    /// Snippets skipped due to blank group names or empty title+body.
    pub snippets_skipped: u32,
    /// Total `History Clip` entries pruned by post-import retention GC.
    pub history_clips_pruned_by_gc: u32,
}

impl ExternalImportReport {
    /// Creates an all-zero [`ExternalImportReport`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl From<fc::ExternalImportReport> for ExternalImportReport {
    fn from(report: fc::ExternalImportReport) -> Self {
        Self {
            history_clips_imported: narrow(report.history_clips_imported),
            pinned_clips_imported: narrow(report.pinned_clips_imported),
            clips_deduplicated: narrow(report.clips_deduplicated),
            clips_skipped: narrow(report.clips_skipped),
            snippet_groups_created: narrow(report.snippet_groups_created),
            snippet_groups_merged: narrow(report.snippet_groups_merged),
            snippets_imported: narrow(report.snippets_imported),
            snippets_deduplicated: narrow(report.snippets_deduplicated),
            snippets_skipped: narrow(report.snippets_skipped),
            history_clips_pruned_by_gc: narrow(report.history_clips_pruned_by_gc),
        }
    }
}
