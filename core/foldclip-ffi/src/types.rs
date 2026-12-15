//! Foreign-facing mirror of the `foldclip-core` domain types.
//!
//! `foldclip-core` deliberately stays free of FFI derives, so every type crossing the boundary is
//! mirrored here with identical names and a `From` conversion in each direction it travels.

use foldclip_core as core;

/// Narrows a `usize` count to the `u32` UniFFI carries, saturating instead of wrapping.
fn narrow(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// Widens a `u32` coming from foreign code to `usize` without allocation.
pub(crate) fn widen(value: u32) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}

/// Whether a clip is text or an image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum ClipKind {
    /// UTF-8 text stored as `history/**/*.txt` or `pinned/*.txt`.
    Text,
    /// PNG / JPEG / WebP / GIF bytes.
    Image,
}
impl std::fmt::Display for ClipKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Text => "text",
            Self::Image => "image",
        })
    }
}

impl From<core::ClipKind> for ClipKind {
    fn from(kind: core::ClipKind) -> Self {
        match kind {
            core::ClipKind::Text => Self::Text,
            core::ClipKind::Image => Self::Image,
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

impl From<core::ClipZone> for ClipZone {
    fn from(zone: core::ClipZone) -> Self {
        match zone {
            core::ClipZone::History => Self::History,
            core::ClipZone::Pinned => Self::Pinned,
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
    /// Absolute path of the cached thumbnail, when one exists in the `Local Cache`.
    pub thumbnail_path: Option<String>,
}

impl From<core::ClipSummary> for ClipSummary {
    fn from(summary: core::ClipSummary) -> Self {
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
            thumbnail_path: summary.thumbnail_path,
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

impl From<core::FoldGroup> for FoldGroup {
    fn from(group: core::FoldGroup) -> Self {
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

impl From<core::HistoryOverview> for HistoryOverview {
    fn from(overview: core::HistoryOverview) -> Self {
        Self {
            pinned: overview.pinned.into_iter().map(ClipSummary::from).collect(),
            visible_history: overview
                .visible_history
                .into_iter()
                .map(ClipSummary::from)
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

impl From<SearchScope> for core::SearchScope {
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

impl From<core::SnippetSummary> for SnippetSummary {
    fn from(summary: core::SnippetSummary) -> Self {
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

impl From<core::Snippet> for Snippet {
    fn from(snippet: core::Snippet) -> Self {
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

impl From<core::SnippetGroup> for SnippetGroup {
    fn from(group: core::SnippetGroup) -> Self {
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

impl From<core::SearchResults> for SearchResults {
    fn from(results: core::SearchResults) -> Self {
        Self {
            clips: results.clips.into_iter().map(ClipSummary::from).collect(),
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

impl From<core::SyncFolderStats> for SyncFolderStats {
    fn from(stats: core::SyncFolderStats) -> Self {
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
    /// Cached thumbnails removed from the `Local Cache`.
    pub thumbnails_removed: u32,
    /// Emptied `history/YYYY-MM-DD/` directories removed.
    pub empty_date_dirs_removed: u32,
}

impl From<core::GcReport> for GcReport {
    fn from(report: core::GcReport) -> Self {
        Self {
            clips_removed: narrow(report.clips_removed),
            sidecars_removed: narrow(report.sidecars_removed),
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

impl From<ClipOrigin> for core::ClipOrigin {
    fn from(origin: ClipOrigin) -> Self {
        Self {
            source_app: origin.source_app,
            source_app_name: origin.source_app_name,
            device: origin.device,
        }
    }
}

/// Whether a written clip gets a `Sidecar`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SidecarOption {
    /// No `Sidecar`.
    Disabled,
    /// Write a `Sidecar` with the given provenance.
    Enabled(ClipOrigin),
}

impl Default for SidecarOption {
    fn default() -> Self {
        Self::Disabled
    }
}

impl From<SidecarOption> for core::SidecarOption {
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

impl From<WriteClipOptions> for core::WriteClipOptions {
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

impl From<core::WrittenClip> for WrittenClip {
    fn from(written: core::WrittenClip) -> Self {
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

impl From<core::ClipWriteOutcome> for ClipWriteOutcome {
    fn from(outcome: core::ClipWriteOutcome) -> Self {
        match outcome {
            core::ClipWriteOutcome::Written(written) => Self::Written(written.into()),
            core::ClipWriteOutcome::SkippedPinned {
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

impl From<core::MovedClip> for MovedClip {
    fn from(moved: core::MovedClip) -> Self {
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

impl From<OrderUpdate> for core::OrderUpdate {
    fn from(update: OrderUpdate) -> Self {
        match update {
            OrderUpdate::Keep => Self::Keep,
            OrderUpdate::Clear => Self::Clear,
            OrderUpdate::Set(order) => Self::Set(order),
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

impl From<CreateSnippetGroupRequest> for core::CreateSnippetGroupRequest {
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

impl From<UpdateSnippetGroupRequest> for core::UpdateSnippetGroupRequest {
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

impl From<CreateSnippetRequest> for core::CreateSnippetRequest {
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

impl From<UpdateSnippetRequest> for core::UpdateSnippetRequest {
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
}

impl From<core::CoreEvent> for CoreEvent {
    fn from(event: core::CoreEvent) -> Self {
        match event {
            core::CoreEvent::HistoryChanged {
                added,
                updated,
                removed,
            } => Self::HistoryChanged {
                added: narrow(added),
                updated: narrow(updated),
                removed: narrow(removed),
            },
            core::CoreEvent::PinnedChanged {
                added,
                updated,
                removed,
            } => Self::PinnedChanged {
                added: narrow(added),
                updated: narrow(updated),
                removed: narrow(removed),
            },
            core::CoreEvent::SnippetsChanged {
                added,
                updated,
                removed,
            } => Self::SnippetsChanged {
                added: narrow(added),
                updated: narrow(updated),
                removed: narrow(removed),
            },
            core::CoreEvent::ConflictDetected {
                relative_path,
                message,
            } => Self::ConflictDetected {
                relative_path,
                message,
            },
            core::CoreEvent::ConfigWarning { field, message } => {
                Self::ConfigWarning { field, message }
            }
        }
    }
}
