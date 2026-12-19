//! Device-local SQLite + FTS5 `Local Cache`, single-transaction incremental `Reconcile`,
//! `Fold Group` pagination, and hybrid CJK/Latin search.

mod clear;
mod file_clip;
mod gc;
mod query;
mod reconcile;
mod row_map;
mod schema;
mod snapshot;
mod split_reconcile;
mod store;
mod thumbnails;

pub use clear::ClearHistoryReport;
pub use file_clip::{is_local_file_clip_path, LOCAL_FILE_CLIP_PREFIX};
pub(crate) use gc::run_gc_split;
pub use gc::GcReport;
#[cfg(not(test))]
pub(crate) use split_reconcile::reconcile_split;
#[cfg(test)]
pub(crate) use split_reconcile::reconcile_split_with_hooks;
pub use thumbnails::{THUMBNAILS_DIR_NAME, THUMBNAIL_MAX_DIMENSION};

use std::collections::HashMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use rusqlite::Connection;

use crate::error::FoldclipError;
use crate::model::{ClipKind, ClipSummary, FoldGroup, SnippetSummary};
use snapshot::FileStat;
use thumbnails::ThumbnailQueue;

pub(super) fn remove_file_if_present(path: &Path) -> Result<bool, FoldclipError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
        Err(err) => Err(FoldclipError::Io(err)),
    }
}

/// SQLite index file name stored inside the `Local Cache` directory.
pub const INDEX_DB_FILE_NAME: &str = "index.db";

/// Current `Local Cache` SQLite schema version (`PRAGMA user_version`).
pub const CURRENT_CACHE_SCHEMA: i32 = 2;

/// Text size threshold (2 MiB) above which FTS5 indexing truncates to [`MAX_LARGE_TEXT_INDEX_BYTES`].
pub const LARGE_TEXT_INDEX_THRESHOLD_BYTES: u64 = 2 * 1024 * 1024;

/// Maximum UTF-8 bytes indexed in `Local Cache` for payloads exceeding 2 MiB (64 KiB).
pub const MAX_LARGE_TEXT_INDEX_BYTES: usize = 64 * 1024;

/// Maximum number of clips committed per SQLite transaction during split-phase background `Reconcile`.
pub(crate) const RECONCILE_BATCH_SIZE: usize = 100;

const DEFAULT_SEARCH_LIMIT: usize = 50;
pub(super) const MINIMUM_TRIGRAM_TERM_CHARS: usize = 3;

/// Classification for non-fatal warnings emitted during `Reconcile`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReconcileWarningKind {
    /// A text clip file contained invalid UTF-8 bytes.
    InvalidUtf8,
    /// A file exceeded the configured maximum payload size.
    PayloadTooLarge,
    /// An image clip file failed magic header or dimension validation.
    InvalidImage,
    /// A paired `.meta.toml` `Sidecar` was malformed and ignored.
    InvalidSidecar,
    /// A `_folder.toml` or `Snippet` file failed validation and fell back or was skipped.
    InvalidSnippetMetadata,
    /// A file could not be read due to an underlying I/O error.
    UnreadableFile,
    /// A Syncthing conflict copy was detected under `snippets/`.
    ConflictSnippet,
}

/// A newly synced `History Clip` that became the newest history item during a runtime `Reconcile`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncAutoCopyCandidate {
    /// Path relative to the `Sync Folder` root (POSIX `/` separators).
    pub relative_path: String,
    /// Creation timestamp recorded for the candidate, in Unix milliseconds.
    pub created_at_ms: i64,
    /// Payload kind (`Text` or `Image`).
    pub kind: ClipKind,
}

/// Non-fatal warning recorded during incremental `Reconcile`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReconcileWarning {
    /// Path relative to the `Sync Folder` root (POSIX `/` separators).
    pub relative_path: String,
    /// Category of the warning.
    pub kind: ReconcileWarningKind,
    /// Human-readable diagnostic message.
    pub message: String,
}

impl LocalCache {
    /// Returns a sync auto-copy candidate when the newest `History Clip` after a runtime
    /// `Reconcile` is one of `added_history_paths` and is not a local-only `File Clip`.
    pub(crate) fn sync_auto_copy_candidate(
        &self,
        added_history_paths: &[String],
    ) -> Result<Option<SyncAutoCopyCandidate>, FoldclipError> {
        if added_history_paths.is_empty() {
            return Ok(None);
        }
        let Some(latest) = self.latest_history_clip()? else {
            return Ok(None);
        };
        if latest.kind == ClipKind::File
            || !added_history_paths
                .iter()
                .any(|path| path == &latest.relative_path)
        {
            return Ok(None);
        }
        Ok(Some(SyncAutoCopyCandidate {
            relative_path: latest.relative_path,
            created_at_ms: latest.created_at_ms,
            kind: latest.kind,
        }))
    }
}

/// Summary counters and warnings produced by [`LocalCache::reconcile`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReconcileReport {
    /// Number of newly discovered `Clip` files indexed.
    pub clips_added: usize,
    /// Number of modified `Clip` files (or sidecar changes) re-indexed.
    pub clips_updated: usize,
    /// Number of deleted `Clip` records removed from `Local Cache`.
    pub clips_removed: usize,
    /// Number of unchanged `Clip` files skipped via `stat` comparison.
    pub clips_unchanged: usize,
    /// Number of newly discovered `History Clip` files indexed.
    pub history_added: usize,
    /// Number of modified `History Clip` files re-indexed.
    pub history_updated: usize,
    /// Number of deleted `History Clip` records removed from `Local Cache`.
    pub history_removed: usize,
    /// Number of newly discovered `Pinned Clip` files indexed.
    pub pinned_added: usize,
    /// Number of modified `Pinned Clip` files re-indexed.
    pub pinned_updated: usize,
    /// Number of deleted `Pinned Clip` records removed from `Local Cache`.
    pub pinned_removed: usize,
    /// Number of newly discovered `Snippet` files indexed.
    pub snippets_added: usize,
    /// Number of modified `Snippet` files re-indexed.
    pub snippets_updated: usize,
    /// Number of deleted `Snippet` records removed from `Local Cache`.
    pub snippets_removed: usize,
    /// Number of unchanged `Snippet` files skipped via `stat` comparison.
    pub snippets_unchanged: usize,
    /// Non-fatal warnings encountered while reconciling.
    pub warnings: Vec<ReconcileWarning>,
}

/// Unsearched history overview returning `Pinned Clip` items, directly visible `History Clip`
/// items, and collapsed `Fold Group` ranges.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HistoryOverview {
    /// All `Pinned Clip` entries ordered newest-first.
    pub pinned: Vec<ClipSummary>,
    /// Directly expanded top `History Clip` entries (`<= default_visible_history`).
    pub visible_history: Vec<ClipSummary>,
    /// Collapsed `Fold Group` ranges beyond `visible_history` (e.g. `11–20`).
    pub fold_groups: Vec<FoldGroup>,
    /// Total number of `History Clip` entries currently indexed.
    pub total_history_count: usize,
}

/// Scope selector for [`LocalCache::search`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum SearchScope {
    /// Search only `History Clip` and `Pinned Clip` entries.
    #[default]
    ClipsOnly,
    /// Search both `Clip` entries and enabled `Snippet` entries.
    ClipsAndSnippets,
    /// Search only enabled `Snippet` entries.
    SnippetsOnly,
}

/// Parameters controlling [`LocalCache::search`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SearchOptions {
    /// Whether to search clips, snippets, or both.
    pub scope: SearchScope,
    /// Maximum number of results returned per section (`clips` and `snippets`).
    pub limit: usize,
}

impl SearchOptions {
    /// Creates default search options (`ClipsOnly`, limit `50`).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates search options with an explicit [`SearchScope`] and default limit (`50`).
    #[must_use]
    pub fn with_scope(scope: SearchScope) -> Self {
        Self {
            scope,
            limit: DEFAULT_SEARCH_LIMIT,
        }
    }
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            scope: SearchScope::ClipsOnly,
            limit: DEFAULT_SEARCH_LIMIT,
        }
    }
}

/// Lightweight search results returned by [`LocalCache::search`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchResults {
    /// Matching `ClipSummary` records ordered by relevance and recency.
    pub clips: Vec<ClipSummary>,
    /// Matching `SnippetSummary` records ordered by relevance and `Snippet` sort order.
    pub snippets: Vec<SnippetSummary>,
}

/// Device-local SQLite + FTS5 cache handle (`index.db`), strictly isolated from `Sync Folder`.
#[derive(Debug)]
pub struct LocalCache {
    pub(super) conn: Connection,
    pub(super) cache_dir: PathBuf,
    pub(super) db_path: PathBuf,
    pub(super) thumbnails: ThumbnailQueue,
    pub(super) thumbnails_backfilled: bool,
    pub(super) mutation_generation: u64,
    pub(in crate::local_cache) skipped_snippets: HashMap<String, FileStat>,
}

impl LocalCache {
    #[must_use]
    pub(crate) fn mutation_generation(&self) -> u64 {
        self.mutation_generation
    }

    pub(super) fn bump_mutation_generation(&mut self) {
        self.mutation_generation = self.mutation_generation.wrapping_add(1);
    }
}
