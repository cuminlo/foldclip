//! Device-local SQLite + FTS5 `Local Cache`, single-transaction incremental `Reconcile`,
//! `Fold Group` pagination, and hybrid CJK/Latin search.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use rusqlite::{params, types::Value as SqlValue, Connection, OptionalExtension, Transaction};

use crate::clip::{
    is_supported_image_extension, is_supported_text_extension, to_posix_relative_path,
    BYTES_PER_MIB,
};
use crate::clip_scan::{
    append_bounded_utf8, inspect_clip_for_index, validate_clip_zone_relative_path, ClipWarningKind,
};
use crate::config::{DisplayConfig, SyncConfig};
use crate::error::FoldclipError;
use crate::model::{
    ClipKind, ClipSummary, ClipZone, FoldGroup, SnippetGroup, SnippetSummary, SyncFolderStats,
};
use crate::sidecar::{is_sidecar_path, sidecar_path_for};
use crate::snippet::{
    is_folder_meta_conflict, is_supported_snippet_extension, scan_snippets, SnippetWarningKind,
    FOLDER_META_FILE_NAME,
};
use crate::sync_folder::{
    is_syncthing_conflict, should_ignore_path, SyncFolder, HISTORY_DIR_NAME, PINNED_DIR_NAME,
    SNIPPETS_DIR_NAME,
};

/// SQLite index file name stored inside the `Local Cache` directory.
pub const INDEX_DB_FILE_NAME: &str = "index.db";

/// Current `Local Cache` SQLite schema version (`PRAGMA user_version`).
pub const CURRENT_CACHE_SCHEMA: i32 = 1;

/// Text size threshold (2 MiB) above which FTS5 indexing truncates to [`MAX_LARGE_TEXT_INDEX_BYTES`].
pub const LARGE_TEXT_INDEX_THRESHOLD_BYTES: u64 = 2 * 1024 * 1024;

/// Maximum UTF-8 bytes indexed in `Local Cache` for payloads exceeding 2 MiB (64 KiB).
pub const MAX_LARGE_TEXT_INDEX_BYTES: usize = 64 * 1024;

const DEFAULT_SEARCH_LIMIT: usize = 50;
const MINIMUM_TRIGRAM_TERM_CHARS: usize = 3;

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
    conn: Connection,
    cache_dir: PathBuf,
    db_path: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntryKind {
    Clip,
    Sidecar,
    Snippet,
    GroupMeta,
}

impl EntryKind {
    fn as_db_str(self) -> &'static str {
        match self {
            Self::Clip => "clip",
            Self::Sidecar => "sidecar",
            Self::Snippet => "snippet",
            Self::GroupMeta => "group_meta",
        }
    }

    fn from_db_str(raw: &str) -> rusqlite::Result<Self> {
        match raw {
            "clip" => Ok(Self::Clip),
            "sidecar" => Ok(Self::Sidecar),
            "snippet" => Ok(Self::Snippet),
            "group_meta" => Ok(Self::GroupMeta),
            other => Err(rusqlite::Error::FromSqlConversionFailure(
                1,
                rusqlite::types::Type::Text,
                format!("unknown tracked entry kind '{other}'").into(),
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileStat {
    byte_size: u64,
    mtime_sec: i64,
    mtime_nanos: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TrackedEntry {
    entry_kind: EntryKind,
    stat: FileStat,
}

#[derive(Debug, Default)]
struct DiskSnapshot {
    clips: HashMap<String, FileStat>,
    sidecars: HashMap<String, FileStat>,
    snippets: HashMap<String, FileStat>,
    group_metas: HashMap<String, FileStat>,
}

#[derive(Debug, Clone)]
struct SnippetIndexEntry {
    summary: SnippetSummary,
    indexed_body: String,
}

#[derive(Debug, Default)]
struct ParsedQuery<'a> {
    long_terms: Vec<&'a str>,
    short_terms: Vec<&'a str>,
}

impl<'a> ParsedQuery<'a> {
    fn parse(query: &'a str) -> Self {
        let mut parsed = Self::default();
        for term in query.split_whitespace() {
            if term.chars().count() >= MINIMUM_TRIGRAM_TERM_CHARS {
                parsed.long_terms.push(term);
            } else {
                parsed.short_terms.push(term);
            }
        }
        parsed
    }

    fn is_empty(&self) -> bool {
        self.long_terms.is_empty() && self.short_terms.is_empty()
    }
}

impl LocalCache {
    /// Opens or initializes `<cache_dir>/index.db`, validating that `cache_dir` is strictly outside
    /// `sync_folder`.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidPath`] if `cache_dir` is empty, points to a non-directory
    /// file (including symlinks to non-directories or broken symlinks), or is equal to / nested
    /// inside `sync_folder`; [`FoldclipError::Io`] on directory creation failure; or
    /// [`FoldclipError::LocalCache`] on SQLite initialization failure.
    pub fn open(
        sync_folder: &SyncFolder,
        cache_dir: impl AsRef<Path>,
    ) -> Result<Self, FoldclipError> {
        let cache_path = cache_dir.as_ref();
        if cache_path.as_os_str().is_empty() {
            return Err(FoldclipError::InvalidPath(
                "local cache directory path cannot be empty".to_owned(),
            ));
        }
        match fs::symlink_metadata(cache_path) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    if !cache_path.is_dir() {
                        return Err(FoldclipError::InvalidPath(format!(
                            "local cache path is not a directory: {}",
                            cache_path.display()
                        )));
                    }
                } else if !meta.is_dir() {
                    return Err(FoldclipError::InvalidPath(format!(
                        "local cache path is not a directory: {}",
                        cache_path.display()
                    )));
                }
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(err) => return Err(FoldclipError::Io(err)),
        }

        let normalized_sync = normalize_path_for_containment(sync_folder.root())?;
        let normalized_cache = normalize_path_for_containment(cache_path)?;
        if normalized_cache == normalized_sync || normalized_cache.starts_with(&normalized_sync) {
            return Err(FoldclipError::InvalidPath(format!(
                "local cache directory must not be inside the sync folder: {} (sync folder: {})",
                cache_path.display(),
                sync_folder.root().display()
            )));
        }

        fs::create_dir_all(cache_path)?;
        let db_path = cache_path.join(INDEX_DB_FILE_NAME);
        let conn = Connection::open(&db_path).map_err(sqlite_err)?;

        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA foreign_keys = ON;
            PRAGMA temp_store = MEMORY;
            PRAGMA busy_timeout = 5000;
            ",
        )
        .map_err(sqlite_err)?;

        let mut cache = Self {
            conn,
            cache_dir: cache_path.to_path_buf(),
            db_path,
        };
        cache.ensure_schema()?;
        Ok(cache)
    }

    /// Returns the `Local Cache` directory path.
    #[must_use]
    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    /// Returns the path to `index.db` inside [`LocalCache::cache_dir`].
    #[must_use]
    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    /// Releases idle SQLite page cache memory via `PRAGMA shrink_memory`.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::LocalCache`] if SQLite rejects the pragma.
    pub fn shrink_memory(&self) -> Result<(), FoldclipError> {
        self.conn
            .execute_batch("PRAGMA shrink_memory;")
            .map_err(sqlite_err)
    }

    /// Incrementally reconciles the on-disk `Sync Folder` state into `Local Cache` inside a single
    /// SQLite transaction.
    ///
    /// Performs a fast `stat`-only traversal first (filtering strictly on paths relative to
    /// `folder.root()`), skips unchanged files, streams new/modified clips one at a time inside
    /// the transaction (truncating > 2 MiB text FTS payloads to 64 KiB) to stay within the memory
    /// budget, and removes deleted entries.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::Io`] if directory traversal fails, [`FoldclipError::InvalidPath`]
    /// on malformed `Sync Folder` paths, or [`FoldclipError::LocalCache`] on SQLite failures.
    pub fn reconcile(
        &mut self,
        folder: &SyncFolder,
        config: &SyncConfig,
    ) -> Result<ReconcileReport, FoldclipError> {
        let tracked = self.load_tracked_entries()?;
        let snapshot = scan_disk_snapshot(folder)?;

        let mut report = ReconcileReport::default();

        // Phase 1: Classify clips purely from stat + paired sidecar stat (no file reads).
        struct PendingClip {
            rel_path: String,
            disk_stat: FileStat,
            sidecar_rel: Option<String>,
            sidecar_stat: Option<FileStat>,
            is_existing: bool,
        }

        let mut pending_clips: Vec<PendingClip> = Vec::new();
        let mut clips_to_remove: Vec<String> = Vec::new();
        let mut next_tracked: HashMap<String, TrackedEntry> = HashMap::new();

        for (rel_path, disk_stat) in &snapshot.clips {
            let sidecar_rel = sidecar_path_for(Path::new(rel_path))
                .ok()
                .map(|path| to_posix_relative_path(&path));
            let tracked_clip = tracked.get(rel_path);
            let sidecar_disk = sidecar_rel
                .as_deref()
                .and_then(|rel| snapshot.sidecars.get(rel))
                .copied();
            let sidecar_tracked = sidecar_rel.as_deref().and_then(|rel| tracked.get(rel));

            let clip_unchanged = tracked_clip.is_some_and(|entry| {
                entry.entry_kind == EntryKind::Clip && entry.stat == *disk_stat
            });
            let sidecar_unchanged = match (sidecar_disk, sidecar_tracked) {
                (None, None) => true,
                (Some(d), Some(t)) => t.entry_kind == EntryKind::Sidecar && t.stat == d,
                _ => false,
            };

            if clip_unchanged && sidecar_unchanged {
                report.clips_unchanged += 1;
                next_tracked.insert(
                    rel_path.clone(),
                    TrackedEntry {
                        entry_kind: EntryKind::Clip,
                        stat: *disk_stat,
                    },
                );
                if let (Some(sc_rel), Some(sc_stat)) = (sidecar_rel, sidecar_disk) {
                    next_tracked.insert(
                        sc_rel,
                        TrackedEntry {
                            entry_kind: EntryKind::Sidecar,
                            stat: sc_stat,
                        },
                    );
                }
            } else {
                pending_clips.push(PendingClip {
                    rel_path: rel_path.clone(),
                    disk_stat: *disk_stat,
                    sidecar_rel,
                    sidecar_stat: sidecar_disk,
                    is_existing: tracked_clip.is_some(),
                });
            }
        }

        for (rel_path, entry) in &tracked {
            if entry.entry_kind == EntryKind::Clip && !snapshot.clips.contains_key(rel_path) {
                clips_to_remove.push(rel_path.clone());
            }
        }

        // Phase 2: Check whether any snippet or group metadata file (including conflict copies) changed.
        let snippets_dirty =
            has_entry_kind_changes(&tracked, &snapshot.snippets, EntryKind::Snippet)
                || has_entry_kind_changes(&tracked, &snapshot.group_metas, EntryKind::GroupMeta);

        let group_meta_changed =
            has_entry_kind_changes(&tracked, &snapshot.group_metas, EntryKind::GroupMeta);

        if !snippets_dirty {
            report.snippets_unchanged = snapshot.snippets.len();
            for (rel_path, stat) in &snapshot.snippets {
                next_tracked.insert(
                    rel_path.clone(),
                    TrackedEntry {
                        entry_kind: EntryKind::Snippet,
                        stat: *stat,
                    },
                );
            }
            for (rel_path, stat) in &snapshot.group_metas {
                next_tracked.insert(
                    rel_path.clone(),
                    TrackedEntry {
                        entry_kind: EntryKind::GroupMeta,
                        stat: *stat,
                    },
                );
            }
        }

        if pending_clips.is_empty() && clips_to_remove.is_empty() && !snippets_dirty {
            return Ok(report);
        }

        // Phase 3: Execute all reads and mutations inside one SQLite transaction, streaming one
        // clip at a time so at most a single clip payload resides in memory concurrently.
        let tx = self.conn.transaction().map_err(sqlite_err)?;

        for rel in &clips_to_remove {
            delete_clip_row(&tx, rel)?;
            report.clips_removed += 1;
        }

        for item in pending_clips {
            let mut clip_warnings = Vec::new();
            match inspect_clip_for_index(
                folder,
                config,
                Path::new(&item.rel_path),
                Some(&mut clip_warnings),
            ) {
                Ok(indexed) => {
                    upsert_clip_row(&tx, &indexed)?;
                    if item.is_existing {
                        report.clips_updated += 1;
                    } else {
                        report.clips_added += 1;
                    }
                    next_tracked.insert(
                        item.rel_path,
                        TrackedEntry {
                            entry_kind: EntryKind::Clip,
                            stat: item.disk_stat,
                        },
                    );
                    if let (Some(sc_rel), Some(sc_stat)) = (item.sidecar_rel, item.sidecar_stat) {
                        next_tracked.insert(
                            sc_rel,
                            TrackedEntry {
                                entry_kind: EntryKind::Sidecar,
                                stat: sc_stat,
                            },
                        );
                    }
                }
                Err(err) => {
                    if let Some(warning) = clip_error_to_warning(&item.rel_path, &err) {
                        report.warnings.push(warning);
                    }
                    if item.is_existing {
                        delete_clip_row(&tx, &item.rel_path)?;
                        report.clips_removed += 1;
                    }
                }
            }

            for warning in clip_warnings {
                report.warnings.push(ReconcileWarning {
                    relative_path: warning.relative_path,
                    kind: map_clip_warning_kind(warning.kind),
                    message: warning.message,
                });
            }
        }

        if snippets_dirty {
            let catalog = scan_snippets(folder)?;
            for warning in catalog.warnings {
                report.warnings.push(ReconcileWarning {
                    relative_path: warning.relative_path,
                    kind: map_snippet_warning_kind(warning.kind),
                    message: warning.message,
                });
            }

            let mut old_snippet_paths: HashSet<String> = tracked
                .iter()
                .filter(|(_, entry)| entry.entry_kind == EntryKind::Snippet)
                .map(|(path, _)| path.clone())
                .collect();

            let mut entries = Vec::with_capacity(catalog.snippets.len());
            let mut upserted_snippets = Vec::new();
            for snippet in catalog.snippets {
                let rel = snippet.summary.relative_path.clone();
                let existed = old_snippet_paths.remove(&rel);
                if let Some(stat) = snapshot.snippets.get(&rel) {
                    next_tracked.insert(
                        rel.clone(),
                        TrackedEntry {
                            entry_kind: EntryKind::Snippet,
                            stat: *stat,
                        },
                    );
                }

                let indexed_body = truncate_for_index(&snippet.body);
                let entry = SnippetIndexEntry {
                    summary: snippet.summary,
                    indexed_body,
                };

                if !existed {
                    report.snippets_added += 1;
                    upserted_snippets.push(entry.clone());
                } else {
                    let file_unchanged = tracked
                        .get(&rel)
                        .zip(snapshot.snippets.get(&rel))
                        .is_some_and(|(t, d)| t.stat == *d);
                    let meta_changed = has_ancestor_group_meta_changed(&rel, &tracked, &snapshot);
                    if file_unchanged && !meta_changed {
                        report.snippets_unchanged += 1;
                    } else {
                        report.snippets_updated += 1;
                        upserted_snippets.push(entry.clone());
                    }
                }
                entries.push(entry);
            }

            for (rel_path, stat) in &snapshot.group_metas {
                next_tracked.insert(
                    rel_path.clone(),
                    TrackedEntry {
                        entry_kind: EntryKind::GroupMeta,
                        stat: *stat,
                    },
                );
            }

            let mut removed_snippet_paths: Vec<String> = old_snippet_paths.into_iter().collect();
            removed_snippet_paths.sort();
            report.snippets_removed = removed_snippet_paths.len();

            apply_snippet_group_changes(&tx, &catalog.groups)?;
            if group_meta_changed {
                replace_all_snippets(&tx, &entries)?;
            } else {
                apply_snippet_changes(&tx, &removed_snippet_paths, &upserted_snippets)?;
            }
        }

        sync_tracked_files(&tx, &tracked, &next_tracked)?;
        tx.commit().map_err(sqlite_err)?;

        Ok(report)
    }

    /// Returns the unsearched history overview: all `Pinned Clip` items, the top
    /// `default_visible_history` `History Clip` items, and collapsed `Fold Group` ranges.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidConfig`] if `display.fold_group_size == 0`, or
    /// [`FoldclipError::LocalCache`] if the SQLite query fails.
    pub fn query_history_overview(
        &self,
        display: &DisplayConfig,
    ) -> Result<HistoryOverview, FoldclipError> {
        if display.fold_group_size == 0 {
            return Err(FoldclipError::InvalidConfig(
                "display.fold_group_size must be at least 1".to_owned(),
            ));
        }

        let pinned = self.query_zone_clips(ClipZone::Pinned, None, 0)?;

        let total_history_i64: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM clips WHERE zone = 'history'",
                [],
                |row| row.get(0),
            )
            .map_err(sqlite_err)?;
        let total_history_count = usize::try_from(total_history_i64).unwrap_or(0);

        let visible_limit = usize::try_from(display.default_visible_history).unwrap_or(usize::MAX);
        let visible_history = if visible_limit == 0 {
            Vec::new()
        } else {
            self.query_zone_clips(ClipZone::History, Some(visible_limit), 0)?
        };

        let fold_size = usize::try_from(display.fold_group_size).unwrap_or(1);
        let remaining = total_history_count.saturating_sub(visible_history.len());
        let mut fold_groups = Vec::new();
        let mut offset = 0usize;
        let mut index = 0usize;
        while offset < remaining {
            let count = (remaining - offset).min(fold_size);
            let start_rank = visible_history.len() + offset + 1;
            let end_rank = start_rank + count - 1;
            fold_groups.push(FoldGroup {
                index,
                start_rank,
                end_rank,
                count,
            });
            offset += count;
            index += 1;
        }

        Ok(HistoryOverview {
            pinned,
            visible_history,
            fold_groups,
            total_history_count,
        })
    }

    /// Queries the `ClipSummary` items inside a specific collapsed `Fold Group` (`group_index`).
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidConfig`] if `display.fold_group_size == 0`, or
    /// [`FoldclipError::LocalCache`] if the SQLite query fails.
    pub fn query_fold_group_clips(
        &self,
        display: &DisplayConfig,
        group_index: usize,
    ) -> Result<Vec<ClipSummary>, FoldclipError> {
        if display.fold_group_size == 0 {
            return Err(FoldclipError::InvalidConfig(
                "display.fold_group_size must be at least 1".to_owned(),
            ));
        }

        let visible = usize::try_from(display.default_visible_history).unwrap_or(usize::MAX);
        let group_size = usize::try_from(display.fold_group_size).unwrap_or(1);
        let Some(group_offset) = group_index.checked_mul(group_size) else {
            return Ok(Vec::new());
        };
        let Some(offset) = visible.checked_add(group_offset) else {
            return Ok(Vec::new());
        };

        self.query_zone_clips(ClipZone::History, Some(group_size), offset)
    }

    /// Lazily loads the full UTF-8 text payload of a `Clip` directly from `Sync Folder` on demand,
    /// enforcing `config.history.max_text_size_mb` to respect the memory budget.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidPath`] if `relative_path` is not a valid `history/` or
    /// `pinned/` text path, [`FoldclipError::NotFound`] if the file does not exist,
    /// [`FoldclipError::PayloadTooLarge`] if the file exceeds `max_text_size_mb`,
    /// [`FoldclipError::InvalidUtf8`] if the file contains invalid UTF-8, or [`FoldclipError::Io`]
    /// on filesystem read errors.
    pub fn load_clip_text(
        &self,
        folder: &SyncFolder,
        config: &SyncConfig,
        relative_path: &str,
    ) -> Result<String, FoldclipError> {
        let (_zone, normalized_rel) = validate_clip_zone_relative_path(Path::new(relative_path))?;
        let posix_rel = to_posix_relative_path(&normalized_rel);
        let abs_path = folder.root().join(&normalized_rel);

        let metadata = match fs::symlink_metadata(&abs_path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == ErrorKind::NotFound => {
                return Err(FoldclipError::NotFound(format!("clip file {posix_rel}")));
            }
            Err(err) => return Err(FoldclipError::Io(err)),
        };
        if !metadata.is_file() {
            return Err(FoldclipError::InvalidPath(format!(
                "clip path is not a regular file: {posix_rel}"
            )));
        }

        let ext = normalized_rel
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or_default();
        if !is_supported_text_extension(ext) {
            return Err(FoldclipError::InvalidPath(format!(
                "clip is not a supported text file: {posix_rel}"
            )));
        }

        let byte_size = metadata.len();
        let max_bytes = u64::from(config.history.max_text_size_mb).saturating_mul(BYTES_PER_MIB);
        if byte_size > max_bytes {
            return Err(FoldclipError::PayloadTooLarge {
                kind: ClipKind::Text,
                byte_size,
                max_bytes,
            });
        }

        let capacity = usize::try_from(byte_size).unwrap_or(0);
        let mut file = File::open(&abs_path)?;
        let mut bytes = Vec::with_capacity(capacity);
        file.read_to_end(&mut bytes)?;

        String::from_utf8(bytes).map_err(|err| FoldclipError::InvalidUtf8 {
            path: abs_path,
            source: std::io::Error::new(ErrorKind::InvalidData, err.utf8_error()),
        })
    }

    /// Searches indexed `Clip` and/or enabled `Snippet` summaries using hybrid FTS5 `trigram`
    /// (>= 3 character terms) and `LIKE` fallback (1–2 character CJK/Latin short terms).
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::LocalCache`] if the SQLite query fails.
    pub fn search(
        &self,
        query: &str,
        options: SearchOptions,
    ) -> Result<SearchResults, FoldclipError> {
        let parsed = ParsedQuery::parse(query);
        if parsed.is_empty() || options.limit == 0 {
            return Ok(SearchResults::default());
        }

        let mut results = SearchResults::default();
        if matches!(
            options.scope,
            SearchScope::ClipsOnly | SearchScope::ClipsAndSnippets
        ) {
            results.clips = self.search_clips(&parsed, options.limit)?;
        }
        if matches!(
            options.scope,
            SearchScope::SnippetsOnly | SearchScope::ClipsAndSnippets
        ) {
            results.snippets = self.search_snippets(&parsed, options.limit)?;
        }

        Ok(results)
    }

    /// Returns aggregate counts and byte totals from `Local Cache`.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::LocalCache`] if SQLite queries fail.
    pub fn stats(&self) -> Result<SyncFolderStats, FoldclipError> {
        let history_count_i64: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM clips WHERE zone = 'history'",
                [],
                |row| row.get(0),
            )
            .map_err(sqlite_err)?;
        let pinned_count_i64: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM clips WHERE zone = 'pinned'",
                [],
                |row| row.get(0),
            )
            .map_err(sqlite_err)?;
        let snippet_group_count_i64: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM snippet_groups", [], |row| row.get(0))
            .map_err(sqlite_err)?;
        let snippet_count_i64: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM snippets", [], |row| row.get(0))
            .map_err(sqlite_err)?;
        let total_bytes_i64: i64 = self
            .conn
            .query_row(
                "SELECT COALESCE(SUM(byte_size), 0) FROM tracked_files",
                [],
                |row| row.get(0),
            )
            .map_err(sqlite_err)?;

        Ok(SyncFolderStats {
            history_count: usize::try_from(history_count_i64).unwrap_or(0),
            pinned_count: usize::try_from(pinned_count_i64).unwrap_or(0),
            snippet_group_count: usize::try_from(snippet_group_count_i64).unwrap_or(0),
            snippet_count: usize::try_from(snippet_count_i64).unwrap_or(0),
            total_bytes: u64::try_from(total_bytes_i64).unwrap_or(0),
        })
    }

    fn ensure_schema(&mut self) -> Result<(), FoldclipError> {
        let version: i32 = self
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(sqlite_err)?;
        if version == CURRENT_CACHE_SCHEMA {
            return Ok(());
        }

        let tx = self.conn.transaction().map_err(sqlite_err)?;
        tx.execute_batch(
            "
            DROP TABLE IF EXISTS clips_fts;
            DROP TABLE IF EXISTS snippets_fts;
            DROP TABLE IF EXISTS clips;
            DROP TABLE IF EXISTS snippets;
            DROP TABLE IF EXISTS snippet_groups;
            DROP TABLE IF EXISTS tracked_files;

            CREATE TABLE tracked_files (
                relative_path TEXT PRIMARY KEY,
                entry_kind TEXT NOT NULL,
                byte_size INTEGER NOT NULL,
                mtime_sec INTEGER NOT NULL,
                mtime_nanos INTEGER NOT NULL
            );

            CREATE TABLE clips (
                id TEXT PRIMARY KEY,
                zone TEXT NOT NULL,
                kind TEXT NOT NULL,
                hash TEXT NOT NULL,
                created_at_ms INTEGER NOT NULL,
                preview_text TEXT NOT NULL,
                byte_size INTEGER NOT NULL,
                relative_path TEXT NOT NULL UNIQUE,
                sidecar_relative_path TEXT,
                source_app TEXT,
                source_app_name TEXT,
                device TEXT,
                image_width INTEGER,
                image_height INTEGER,
                indexed_text TEXT NOT NULL
            );

            CREATE INDEX idx_clips_zone_created
                ON clips(zone, created_at_ms DESC, relative_path ASC);

            CREATE VIRTUAL TABLE clips_fts USING fts5(
                indexed_text,
                source_app_name,
                device,
                content='clips',
                content_rowid='rowid',
                tokenize = 'trigram'
            );

            CREATE TABLE snippet_groups (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                dir_name TEXT NOT NULL,
                sort_order INTEGER NOT NULL,
                enabled INTEGER NOT NULL,
                snippet_count INTEGER NOT NULL
            );

            CREATE TABLE snippets (
                id TEXT PRIMARY KEY,
                group_id TEXT NOT NULL,
                group_name TEXT NOT NULL,
                title TEXT NOT NULL,
                sort_order INTEGER NOT NULL,
                enabled INTEGER NOT NULL,
                relative_path TEXT NOT NULL UNIQUE,
                has_conflict INTEGER NOT NULL,
                indexed_body TEXT NOT NULL
            );

            CREATE INDEX idx_snippets_enabled_order
                ON snippets(enabled, sort_order ASC, relative_path ASC);

            CREATE VIRTUAL TABLE snippets_fts USING fts5(
                title,
                indexed_body,
                group_name,
                content='snippets',
                content_rowid='rowid',
                tokenize = 'trigram'
            );
            ",
        )
        .map_err(sqlite_err)?;
        tx.pragma_update(None, "user_version", CURRENT_CACHE_SCHEMA)
            .map_err(sqlite_err)?;
        tx.commit().map_err(sqlite_err)?;
        Ok(())
    }

    fn load_tracked_entries(&self) -> Result<HashMap<String, TrackedEntry>, FoldclipError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT relative_path, entry_kind, byte_size, mtime_sec, mtime_nanos FROM tracked_files",
            )
            .map_err(sqlite_err)?;
        let rows = stmt
            .query_map([], |row| {
                let rel_path: String = row.get(0)?;
                let entry_kind_raw: String = row.get(1)?;
                let entry_kind = EntryKind::from_db_str(&entry_kind_raw)?;
                let byte_size_i64: i64 = row.get(2)?;
                let byte_size = u64::try_from(byte_size_i64).map_err(|_| {
                    rusqlite::Error::FromSqlConversionFailure(
                        2,
                        rusqlite::types::Type::Integer,
                        format!("negative tracked byte_size: {byte_size_i64}").into(),
                    )
                })?;
                let mtime_sec: i64 = row.get(3)?;
                let mtime_nanos: i64 = row.get(4)?;
                Ok((
                    rel_path,
                    TrackedEntry {
                        entry_kind,
                        stat: FileStat {
                            byte_size,
                            mtime_sec,
                            mtime_nanos,
                        },
                    },
                ))
            })
            .map_err(sqlite_err)?;

        let mut map = HashMap::new();
        for row in rows {
            let (path, entry) = row.map_err(sqlite_err)?;
            map.insert(path, entry);
        }
        Ok(map)
    }

    fn query_zone_clips(
        &self,
        zone: ClipZone,
        limit: Option<usize>,
        offset: usize,
    ) -> Result<Vec<ClipSummary>, FoldclipError> {
        let zone_str = zone_to_db(zone);
        let limit_i64 = match limit {
            Some(v) => i64::try_from(v).unwrap_or(i64::MAX),
            None => -1,
        };
        let offset_i64 = i64::try_from(offset).unwrap_or(i64::MAX);

        let mut stmt = self
            .conn
            .prepare(
                "
                SELECT id, zone, kind, hash, created_at_ms, preview_text, byte_size,
                       relative_path, source_app, source_app_name, device,
                       image_width, image_height
                FROM clips
                WHERE zone = ?1
                ORDER BY created_at_ms DESC, relative_path ASC
                LIMIT ?2 OFFSET ?3
                ",
            )
            .map_err(sqlite_err)?;

        let rows = stmt
            .query_map(params![zone_str, limit_i64, offset_i64], map_clip_summary)
            .map_err(sqlite_err)?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(sqlite_err)?);
        }
        Ok(out)
    }

    fn search_clips(
        &self,
        query: &ParsedQuery<'_>,
        limit: usize,
    ) -> Result<Vec<ClipSummary>, FoldclipError> {
        let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);

        let mut sql = String::from(
            "SELECT c.id, c.zone, c.kind, c.hash, c.created_at_ms, c.preview_text, c.byte_size, \
             c.relative_path, c.source_app, c.source_app_name, c.device, \
             c.image_width, c.image_height \
             FROM clips c ",
        );

        let mut bind_values: Vec<SqlValue> = Vec::new();
        let has_fts = !query.long_terms.is_empty();
        if has_fts {
            bind_values.push(SqlValue::Text(build_fts_match_query(&query.long_terms)));
            sql.push_str(
                "JOIN clips_fts ON clips_fts.rowid = c.rowid \
                 WHERE clips_fts MATCH ? ",
            );
        } else {
            sql.push_str("WHERE 1 = 1 ");
        }

        append_like_any_column_filter(
            &mut sql,
            &mut bind_values,
            &query.short_terms,
            &[
                "c.indexed_text",
                "COALESCE(c.source_app_name, '')",
                "COALESCE(c.device, '')",
            ],
        );

        if has_fts {
            sql.push_str(
                "ORDER BY bm25(clips_fts) ASC, c.created_at_ms DESC, c.relative_path ASC LIMIT ?",
            );
        } else {
            sql.push_str(
                "ORDER BY CASE WHEN c.zone = 'pinned' THEN 0 ELSE 1 END ASC, \
                 c.created_at_ms DESC, c.relative_path ASC LIMIT ?",
            );
        }
        bind_values.push(SqlValue::Integer(limit_i64));

        let mut stmt = self.conn.prepare(&sql).map_err(sqlite_err)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(bind_values), map_clip_summary)
            .map_err(sqlite_err)?;

        let mut clips = Vec::new();
        for row in rows {
            clips.push(row.map_err(sqlite_err)?);
        }
        Ok(clips)
    }

    fn search_snippets(
        &self,
        query: &ParsedQuery<'_>,
        limit: usize,
    ) -> Result<Vec<SnippetSummary>, FoldclipError> {
        let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);

        let mut sql = String::from(
            "SELECT s.id, s.group_id, s.group_name, s.title, s.sort_order, s.enabled, \
             s.relative_path, s.has_conflict \
             FROM snippets s ",
        );

        let mut bind_values: Vec<SqlValue> = Vec::new();
        let has_fts = !query.long_terms.is_empty();
        if has_fts {
            bind_values.push(SqlValue::Text(build_fts_match_query(&query.long_terms)));
            sql.push_str(
                "JOIN snippets_fts ON snippets_fts.rowid = s.rowid \
                 WHERE snippets_fts MATCH ? AND s.enabled = 1 ",
            );
        } else {
            sql.push_str("WHERE s.enabled = 1 ");
        }

        append_like_any_column_filter(
            &mut sql,
            &mut bind_values,
            &query.short_terms,
            &["s.title", "s.indexed_body", "s.group_name"],
        );

        if has_fts {
            // Boost title (10.0) and group_name (2.0) over body (1.0).
            sql.push_str(
                "ORDER BY bm25(snippets_fts, 10.0, 1.0, 2.0) ASC, \
                 s.sort_order ASC, s.relative_path ASC LIMIT ?",
            );
        } else {
            sql.push_str("ORDER BY CASE WHEN (");
            for (idx, term) in query.short_terms.iter().enumerate() {
                if idx > 0 {
                    sql.push_str(" OR ");
                }
                sql.push_str("s.title LIKE ? ESCAPE '\\'");
                bind_values.push(SqlValue::Text(build_like_pattern(term)));
            }
            sql.push_str(") THEN 0 ELSE 1 END ASC, s.sort_order ASC, s.relative_path ASC LIMIT ?");
        }
        bind_values.push(SqlValue::Integer(limit_i64));

        let mut stmt = self.conn.prepare(&sql).map_err(sqlite_err)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(bind_values), map_snippet_summary)
            .map_err(sqlite_err)?;

        let mut snippets = Vec::new();
        for row in rows {
            snippets.push(row.map_err(sqlite_err)?);
        }
        Ok(snippets)
    }
}

fn sqlite_err(err: rusqlite::Error) -> FoldclipError {
    FoldclipError::LocalCache(err.to_string())
}

fn normalize_path_for_containment(path: &Path) -> Result<PathBuf, FoldclipError> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };

    let mut existing = abs.as_path();
    let mut suffix_components = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name() else {
            break;
        };
        suffix_components.push(name.to_os_string());
        let Some(parent) = existing.parent() else {
            break;
        };
        existing = parent;
    }

    let mut base = if existing.exists() {
        fs::canonicalize(existing)?
    } else {
        PathBuf::new()
    };

    for comp in suffix_components.into_iter().rev() {
        let comp_path = Path::new(&comp);
        if comp == "." {
            continue;
        }
        if comp == ".." {
            base.pop();
            continue;
        }
        base.push(comp_path);
    }

    // Resolve any remaining lexical `.` / `..` in case no ancestor existed on disk.
    if !existing.exists() {
        let mut normalized = PathBuf::new();
        for component in base.components() {
            match component {
                Component::CurDir => {}
                Component::ParentDir => {
                    normalized.pop();
                }
                Component::RootDir | Component::Prefix(_) | Component::Normal(_) => {
                    normalized.push(component.as_os_str());
                }
            }
        }
        return Ok(normalized);
    }

    Ok(base)
}

fn scan_disk_snapshot(folder: &SyncFolder) -> Result<DiskSnapshot, FoldclipError> {
    let mut snapshot = DiskSnapshot::default();

    let history_dir = folder.history_dir();
    if history_dir.exists() {
        scan_clip_zone_stats(&history_dir, Path::new(HISTORY_DIR_NAME), &mut snapshot)?;
    }

    let pinned_dir = folder.pinned_dir();
    if pinned_dir.exists() {
        scan_clip_zone_stats(&pinned_dir, Path::new(PINNED_DIR_NAME), &mut snapshot)?;
    }

    let snippets_dir = folder.snippets_dir();
    if snippets_dir.exists() {
        scan_snippet_stats(&snippets_dir, Path::new(SNIPPETS_DIR_NAME), &mut snapshot)?;
    }

    Ok(snapshot)
}

fn scan_clip_zone_stats(
    dir_abs: &Path,
    dir_rel: &Path,
    snapshot: &mut DiskSnapshot,
) -> Result<(), FoldclipError> {
    for entry_res in fs::read_dir(dir_abs)? {
        let entry = entry_res?;
        let rel_path = dir_rel.join(entry.file_name());
        if should_ignore_path(&rel_path) {
            continue;
        }

        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            scan_clip_zone_stats(&entry.path(), &rel_path, snapshot)?;
            continue;
        }
        if !file_type.is_file() || is_syncthing_conflict(&rel_path) {
            continue;
        }

        if is_sidecar_path(&rel_path) {
            let meta = entry.metadata()?;
            snapshot
                .sidecars
                .insert(to_posix_relative_path(&rel_path), metadata_to_stat(&meta));
            continue;
        }

        let Some(ext) = rel_path.extension().and_then(|ext| ext.to_str()) else {
            continue;
        };
        if !is_supported_text_extension(ext) && !is_supported_image_extension(ext) {
            continue;
        }

        let meta = entry.metadata()?;
        snapshot
            .clips
            .insert(to_posix_relative_path(&rel_path), metadata_to_stat(&meta));
    }
    Ok(())
}

fn scan_snippet_stats(
    dir_abs: &Path,
    dir_rel: &Path,
    snapshot: &mut DiskSnapshot,
) -> Result<(), FoldclipError> {
    let is_snippets_root = dir_rel == Path::new(SNIPPETS_DIR_NAME);
    for entry_res in fs::read_dir(dir_abs)? {
        let entry = entry_res?;
        let file_name = entry.file_name();
        let rel_path = dir_rel.join(&file_name);
        if should_ignore_path(&rel_path) {
            continue;
        }

        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            scan_snippet_stats(&entry.path(), &rel_path, snapshot)?;
            continue;
        }
        if !file_type.is_file() {
            continue;
        }

        if !is_snippets_root
            && (file_name == FOLDER_META_FILE_NAME
                || file_name.to_str().is_some_and(is_folder_meta_conflict))
        {
            let meta = entry.metadata()?;
            snapshot
                .group_metas
                .insert(to_posix_relative_path(&rel_path), metadata_to_stat(&meta));
            continue;
        }

        let Some(ext) = rel_path.extension().and_then(|ext| ext.to_str()) else {
            continue;
        };
        if !is_supported_snippet_extension(ext) {
            continue;
        }

        let meta = entry.metadata()?;
        snapshot
            .snippets
            .insert(to_posix_relative_path(&rel_path), metadata_to_stat(&meta));
    }
    Ok(())
}

fn metadata_to_stat(meta: &fs::Metadata) -> FileStat {
    let (mtime_sec, mtime_nanos) = match meta.modified() {
        Ok(modified) => match modified.duration_since(UNIX_EPOCH) {
            Ok(dur) => (
                i64::try_from(dur.as_secs()).unwrap_or(i64::MAX),
                i64::from(dur.subsec_nanos()),
            ),
            Err(err) => {
                let dur = err.duration();
                let secs = i64::try_from(dur.as_secs()).unwrap_or(i64::MAX);
                (-secs, i64::from(dur.subsec_nanos()))
            }
        },
        Err(_) => (0, 0),
    };
    FileStat {
        byte_size: meta.len(),
        mtime_sec,
        mtime_nanos,
    }
}

fn has_entry_kind_changes(
    tracked: &HashMap<String, TrackedEntry>,
    disk: &HashMap<String, FileStat>,
    kind: EntryKind,
) -> bool {
    let tracked_count = tracked
        .values()
        .filter(|entry| entry.entry_kind == kind)
        .count();
    if tracked_count != disk.len() {
        return true;
    }
    disk.iter().any(|(path, stat)| {
        tracked
            .get(path)
            .is_none_or(|entry| entry.entry_kind != kind || entry.stat != *stat)
    })
}

fn has_ancestor_group_meta_changed(
    snippet_rel_path: &str,
    tracked: &HashMap<String, TrackedEntry>,
    snapshot: &DiskSnapshot,
) -> bool {
    let Some((dir_part, _)) = snippet_rel_path.rsplit_once('/') else {
        return false;
    };
    let mut current = dir_part;
    while current != SNIPPETS_DIR_NAME
        && current
            .strip_prefix(SNIPPETS_DIR_NAME)
            .is_some_and(|rest| rest.starts_with('/'))
    {
        let meta_rel = format!("{current}/{FOLDER_META_FILE_NAME}");
        let same = match (snapshot.group_metas.get(&meta_rel), tracked.get(&meta_rel)) {
            (None, None) => true,
            (Some(d), Some(t)) => t.entry_kind == EntryKind::GroupMeta && t.stat == *d,
            _ => false,
        };
        if !same {
            return true;
        }
        match current.rsplit_once('/') {
            Some((parent, _)) => current = parent,
            None => break,
        }
    }
    false
}

fn truncate_for_index(text: &str) -> String {
    if u64::try_from(text.len()).is_ok_and(|len| len <= LARGE_TEXT_INDEX_THRESHOLD_BYTES) {
        return text.to_owned();
    }
    let mut out = String::with_capacity(MAX_LARGE_TEXT_INDEX_BYTES);
    let _ = append_bounded_utf8(&mut out, text, MAX_LARGE_TEXT_INDEX_BYTES);
    out
}

fn delete_clip_row(tx: &Transaction<'_>, rel_path: &str) -> Result<(), FoldclipError> {
    let existing: Option<(i64, String, Option<String>, Option<String>)> = tx
        .query_row(
            "SELECT rowid, indexed_text, source_app_name, device FROM clips WHERE relative_path = ?1",
            params![rel_path],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()
        .map_err(sqlite_err)?;

    if let Some((rowid, old_text, old_app, old_device)) = existing {
        tx.execute(
            "INSERT INTO clips_fts(clips_fts, rowid, indexed_text, source_app_name, device) \
             VALUES ('delete', ?1, ?2, ?3, ?4)",
            params![rowid, old_text, old_app, old_device],
        )
        .map_err(sqlite_err)?;
        tx.execute("DELETE FROM clips WHERE rowid = ?1", params![rowid])
            .map_err(sqlite_err)?;
    }

    Ok(())
}

fn upsert_clip_row(
    tx: &Transaction<'_>,
    item: &crate::clip_scan::IndexedClipData,
) -> Result<(), FoldclipError> {
    let parsed = &item.parsed;
    delete_clip_row(tx, &parsed.relative_path)?;

    let zone_str = zone_to_db(parsed.zone);
    let kind_str = kind_to_db(parsed.kind);
    let byte_size_i64 = i64::try_from(parsed.byte_size).unwrap_or(i64::MAX);
    let width_i64 = parsed.image_width.map(i64::from);
    let height_i64 = parsed.image_height.map(i64::from);

    tx.execute(
        "
        INSERT INTO clips (
            id, zone, kind, hash, created_at_ms, preview_text, byte_size,
            relative_path, sidecar_relative_path, source_app, source_app_name,
            device, image_width, image_height, indexed_text
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
        ",
        params![
            parsed.relative_path,
            zone_str,
            kind_str,
            parsed.hash,
            parsed.created_at_ms,
            parsed.preview_text,
            byte_size_i64,
            parsed.relative_path,
            parsed.sidecar_relative_path,
            parsed.source_app,
            parsed.source_app_name,
            parsed.device,
            width_i64,
            height_i64,
            item.indexed_text,
        ],
    )
    .map_err(sqlite_err)?;

    let rowid = tx.last_insert_rowid();
    tx.execute(
        "INSERT INTO clips_fts (rowid, indexed_text, source_app_name, device) \
         VALUES (?1, ?2, ?3, ?4)",
        params![
            rowid,
            item.indexed_text,
            parsed.source_app_name,
            parsed.device,
        ],
    )
    .map_err(sqlite_err)?;

    Ok(())
}

fn apply_snippet_group_changes(
    tx: &Transaction<'_>,
    groups: &[SnippetGroup],
) -> Result<(), FoldclipError> {
    tx.execute("DELETE FROM snippet_groups", [])
        .map_err(sqlite_err)?;
    let mut stmt = tx
        .prepare(
            "
            INSERT INTO snippet_groups (id, name, dir_name, sort_order, enabled, snippet_count)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ",
        )
        .map_err(sqlite_err)?;
    for group in groups {
        let count_i64 = i64::try_from(group.snippet_count).unwrap_or(i64::MAX);
        stmt.execute(params![
            group.id,
            group.name,
            group.dir_name,
            group.order,
            i64::from(group.enabled),
            count_i64,
        ])
        .map_err(sqlite_err)?;
    }
    Ok(())
}

fn replace_all_snippets(
    tx: &Transaction<'_>,
    snippets: &[SnippetIndexEntry],
) -> Result<(), FoldclipError> {
    tx.execute("DELETE FROM snippets", []).map_err(sqlite_err)?;
    let mut ins_snippet = tx
        .prepare(
            "
            INSERT INTO snippets (
                id, group_id, group_name, title, sort_order, enabled,
                relative_path, has_conflict, indexed_body
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
            ",
        )
        .map_err(sqlite_err)?;

    for item in snippets {
        let s = &item.summary;
        ins_snippet
            .execute(params![
                s.id,
                s.group_id,
                s.group_name,
                s.title,
                s.order,
                i64::from(s.enabled),
                s.relative_path,
                i64::from(s.has_conflict),
                item.indexed_body,
            ])
            .map_err(sqlite_err)?;
    }
    drop(ins_snippet);

    tx.execute(
        "INSERT INTO snippets_fts(snippets_fts) VALUES('rebuild')",
        [],
    )
    .map_err(sqlite_err)?;
    Ok(())
}

fn apply_snippet_changes(
    tx: &Transaction<'_>,
    removed_paths: &[String],
    upserted: &[SnippetIndexEntry],
) -> Result<(), FoldclipError> {
    for rel in removed_paths {
        delete_snippet_row(tx, rel)?;
    }
    for item in upserted {
        upsert_snippet_row(tx, item)?;
    }
    Ok(())
}

fn delete_snippet_row(tx: &Transaction<'_>, rel_path: &str) -> Result<(), FoldclipError> {
    let existing: Option<(i64, String, String, String)> = tx
        .query_row(
            "SELECT rowid, title, indexed_body, group_name FROM snippets WHERE relative_path = ?1",
            params![rel_path],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()
        .map_err(sqlite_err)?;

    if let Some((rowid, title, indexed_body, group_name)) = existing {
        tx.execute(
            "INSERT INTO snippets_fts(snippets_fts, rowid, title, indexed_body, group_name) \
             VALUES ('delete', ?1, ?2, ?3, ?4)",
            params![rowid, title, indexed_body, group_name],
        )
        .map_err(sqlite_err)?;
        tx.execute("DELETE FROM snippets WHERE rowid = ?1", params![rowid])
            .map_err(sqlite_err)?;
    }

    Ok(())
}

fn upsert_snippet_row(tx: &Transaction<'_>, item: &SnippetIndexEntry) -> Result<(), FoldclipError> {
    let s = &item.summary;
    delete_snippet_row(tx, &s.relative_path)?;

    tx.execute(
        "
        INSERT INTO snippets (
            id, group_id, group_name, title, sort_order, enabled,
            relative_path, has_conflict, indexed_body
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
        ",
        params![
            s.id,
            s.group_id,
            s.group_name,
            s.title,
            s.order,
            i64::from(s.enabled),
            s.relative_path,
            i64::from(s.has_conflict),
            item.indexed_body,
        ],
    )
    .map_err(sqlite_err)?;

    let rowid = tx.last_insert_rowid();
    tx.execute(
        "INSERT INTO snippets_fts (rowid, title, indexed_body, group_name) \
         VALUES (?1, ?2, ?3, ?4)",
        params![rowid, s.title, item.indexed_body, s.group_name],
    )
    .map_err(sqlite_err)?;

    Ok(())
}

fn sync_tracked_files(
    tx: &Transaction<'_>,
    old_tracked: &HashMap<String, TrackedEntry>,
    next_tracked: &HashMap<String, TrackedEntry>,
) -> Result<(), FoldclipError> {
    let mut del_stmt = tx
        .prepare("DELETE FROM tracked_files WHERE relative_path = ?1")
        .map_err(sqlite_err)?;
    for path in old_tracked.keys() {
        if !next_tracked.contains_key(path) {
            del_stmt.execute(params![path]).map_err(sqlite_err)?;
        }
    }

    let mut upsert_stmt = tx
        .prepare(
            "
            INSERT INTO tracked_files (relative_path, entry_kind, byte_size, mtime_sec, mtime_nanos)
            VALUES (?1, ?2, ?3, ?4, ?5)
            ON CONFLICT(relative_path) DO UPDATE SET
                entry_kind = excluded.entry_kind,
                byte_size = excluded.byte_size,
                mtime_sec = excluded.mtime_sec,
                mtime_nanos = excluded.mtime_nanos
            ",
        )
        .map_err(sqlite_err)?;

    for (path, entry) in next_tracked {
        if old_tracked.get(path) == Some(entry) {
            continue;
        }
        let byte_size_i64 = i64::try_from(entry.stat.byte_size).unwrap_or(i64::MAX);
        upsert_stmt
            .execute(params![
                path,
                entry.entry_kind.as_db_str(),
                byte_size_i64,
                entry.stat.mtime_sec,
                entry.stat.mtime_nanos
            ])
            .map_err(sqlite_err)?;
    }

    Ok(())
}

fn build_fts_match_query(terms: &[&str]) -> String {
    let mut query = String::new();
    for (idx, term) in terms.iter().enumerate() {
        if idx > 0 {
            query.push(' ');
        }
        query.push('"');
        for ch in term.chars() {
            if ch == '"' {
                query.push_str("\"\"");
            } else {
                query.push(ch);
            }
        }
        query.push('"');
    }
    query
}

fn build_like_pattern(term: &str) -> String {
    let mut pattern = String::with_capacity(term.len() + 2);
    pattern.push('%');
    for ch in term.chars() {
        match ch {
            '\\' | '%' | '_' => {
                pattern.push('\\');
                pattern.push(ch);
            }
            other => pattern.push(other),
        }
    }
    pattern.push('%');
    pattern
}

fn append_like_any_column_filter(
    sql: &mut String,
    bind_values: &mut Vec<SqlValue>,
    short_terms: &[&str],
    columns: &[&str],
) {
    use std::fmt::Write as _;

    for term in short_terms {
        let pattern = build_like_pattern(term);
        sql.push_str("AND (");
        for (idx, col) in columns.iter().enumerate() {
            if idx > 0 {
                sql.push_str(" OR ");
            }
            let _ = write!(sql, "{col} LIKE ? ESCAPE '\\'");
            bind_values.push(SqlValue::Text(pattern.clone()));
        }
        sql.push_str(") ");
    }
}

fn zone_to_db(zone: ClipZone) -> &'static str {
    match zone {
        ClipZone::History => "history",
        ClipZone::Pinned => "pinned",
    }
}

fn kind_to_db(kind: ClipKind) -> &'static str {
    match kind {
        ClipKind::Text => "text",
        ClipKind::Image => "image",
    }
}

fn db_to_zone(raw: &str) -> rusqlite::Result<ClipZone> {
    match raw {
        "history" => Ok(ClipZone::History),
        "pinned" => Ok(ClipZone::Pinned),
        other => Err(rusqlite::Error::FromSqlConversionFailure(
            1,
            rusqlite::types::Type::Text,
            format!("unknown clip zone '{other}'").into(),
        )),
    }
}

fn db_to_kind(raw: &str) -> rusqlite::Result<ClipKind> {
    match raw {
        "text" => Ok(ClipKind::Text),
        "image" => Ok(ClipKind::Image),
        other => Err(rusqlite::Error::FromSqlConversionFailure(
            2,
            rusqlite::types::Type::Text,
            format!("unknown clip kind '{other}'").into(),
        )),
    }
}

fn map_clip_summary(row: &rusqlite::Row<'_>) -> rusqlite::Result<ClipSummary> {
    let zone_raw: String = row.get(1)?;
    let kind_raw: String = row.get(2)?;
    let byte_size_i64: i64 = row.get(6)?;
    let byte_size = u64::try_from(byte_size_i64).map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            6,
            rusqlite::types::Type::Integer,
            format!("negative clip byte_size: {byte_size_i64}").into(),
        )
    })?;
    let width_i64: Option<i64> = row.get(11)?;
    let height_i64: Option<i64> = row.get(12)?;
    let image_width = width_i64
        .map(|v| {
            u32::try_from(v).map_err(|_| {
                rusqlite::Error::FromSqlConversionFailure(
                    11,
                    rusqlite::types::Type::Integer,
                    format!("invalid image_width: {v}").into(),
                )
            })
        })
        .transpose()?;
    let image_height = height_i64
        .map(|v| {
            u32::try_from(v).map_err(|_| {
                rusqlite::Error::FromSqlConversionFailure(
                    12,
                    rusqlite::types::Type::Integer,
                    format!("invalid image_height: {v}").into(),
                )
            })
        })
        .transpose()?;

    Ok(ClipSummary {
        id: row.get(0)?,
        zone: db_to_zone(&zone_raw)?,
        kind: db_to_kind(&kind_raw)?,
        hash: row.get(3)?,
        created_at_ms: row.get(4)?,
        preview_text: row.get(5)?,
        byte_size,
        relative_path: row.get(7)?,
        source_app: row.get(8)?,
        source_app_name: row.get(9)?,
        device: row.get(10)?,
        image_width,
        image_height,
    })
}

fn map_snippet_summary(row: &rusqlite::Row<'_>) -> rusqlite::Result<SnippetSummary> {
    let enabled_i64: i64 = row.get(5)?;
    let has_conflict_i64: i64 = row.get(7)?;
    Ok(SnippetSummary {
        id: row.get(0)?,
        group_id: row.get(1)?,
        group_name: row.get(2)?,
        title: row.get(3)?,
        order: row.get(4)?,
        enabled: enabled_i64 != 0,
        relative_path: row.get(6)?,
        has_conflict: has_conflict_i64 != 0,
    })
}

fn map_clip_warning_kind(kind: ClipWarningKind) -> ReconcileWarningKind {
    match kind {
        ClipWarningKind::InvalidUtf8 => ReconcileWarningKind::InvalidUtf8,
        ClipWarningKind::PayloadTooLarge => ReconcileWarningKind::PayloadTooLarge,
        ClipWarningKind::InvalidImage => ReconcileWarningKind::InvalidImage,
        ClipWarningKind::InvalidSidecar => ReconcileWarningKind::InvalidSidecar,
        ClipWarningKind::UnreadableFile => ReconcileWarningKind::UnreadableFile,
    }
}

fn map_snippet_warning_kind(kind: SnippetWarningKind) -> ReconcileWarningKind {
    match kind {
        SnippetWarningKind::GroupMetadataConflict => ReconcileWarningKind::ConflictSnippet,
        SnippetWarningKind::SkippedFile => ReconcileWarningKind::InvalidSnippetMetadata,
    }
}

fn clip_error_to_warning(relative_path: &str, err: &FoldclipError) -> Option<ReconcileWarning> {
    let kind = match err {
        FoldclipError::InvalidUtf8 { .. } => ReconcileWarningKind::InvalidUtf8,
        FoldclipError::PayloadTooLarge { .. } => ReconcileWarningKind::PayloadTooLarge,
        FoldclipError::InvalidImage(_) => ReconcileWarningKind::InvalidImage,
        FoldclipError::Io(_) => ReconcileWarningKind::UnreadableFile,
        _ => return None,
    };
    Some(ReconcileWarning {
        relative_path: relative_path.to_owned(),
        kind,
        message: err.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use tempfile::TempDir;

    use super::*;
    use crate::clip::{
        pin_clip, write_text_history_clip, ClipOrigin, ClipWriteOutcome, SidecarOption,
        WriteClipOptions,
    };
    use crate::model::SidecarMetadata;
    use crate::sidecar::write_sidecar;
    use crate::snippet::{
        create_snippet, create_snippet_group, delete_snippet, update_snippet, update_snippet_group,
        CreateSnippetGroupRequest, CreateSnippetRequest, OrderUpdate, UpdateSnippetGroupRequest,
        UpdateSnippetRequest,
    };
    use crate::sync_folder::atomic_write;

    const BASE_TS_MS: i64 = 1_797_299_580_000;

    fn setup_env() -> (TempDir, SyncFolder, TempDir, LocalCache, SyncConfig) {
        let sync_temp = TempDir::new().expect("create sync temp dir");
        let cache_temp = TempDir::new().expect("create cache temp dir");
        let folder = SyncFolder::init(sync_temp.path()).expect("init sync folder");
        let cache = LocalCache::open(&folder, cache_temp.path()).expect("open local cache");
        (sync_temp, folder, cache_temp, cache, SyncConfig::default())
    }

    fn write_history_text(
        folder: &SyncFolder,
        config: &SyncConfig,
        text: &str,
        created_at_ms: i64,
        sidecar: SidecarOption,
    ) -> String {
        let opts = WriteClipOptions {
            created_at_ms: Some(created_at_ms),
            sidecar,
        };
        match write_text_history_clip(folder, config, text, &opts).expect("write history clip") {
            ClipWriteOutcome::Written(w) => w.relative_path,
            ClipWriteOutcome::SkippedPinned {
                existing_relative_path,
                ..
            } => existing_relative_path,
        }
    }

    #[test]
    fn open_rejects_cache_dir_inside_sync_folder() {
        let sync_temp = TempDir::new().expect("create sync temp dir");
        let folder = SyncFolder::init(sync_temp.path()).expect("init sync folder");

        let err_root = LocalCache::open(&folder, folder.root()).expect_err("reject sync root");
        assert!(matches!(err_root, FoldclipError::InvalidPath(_)));

        let nested_existing = folder.history_dir();
        let err_nested =
            LocalCache::open(&folder, nested_existing).expect_err("reject existing subdir");
        assert!(matches!(err_nested, FoldclipError::InvalidPath(_)));

        let nested_new = folder.root().join("nested/local_cache");
        let err_new = LocalCache::open(&folder, &nested_new).expect_err("reject new subdir");
        assert!(matches!(err_new, FoldclipError::InvalidPath(_)));
        assert!(!nested_new.exists());

        let inside_via_parent = folder.root().join("history/../cache_inside");
        let err_parent =
            LocalCache::open(&folder, &inside_via_parent).expect_err("reject normalized inside");
        assert!(matches!(err_parent, FoldclipError::InvalidPath(_)));

        let outside_cache = TempDir::new().expect("create outside cache dir");
        let _ok = LocalCache::open(&folder, outside_cache.path()).expect("allow outside cache");
        assert!(!folder.root().join(INDEX_DB_FILE_NAME).exists());
    }

    #[test]
    fn incremental_reconcile_handles_add_update_sidecar_and_delete() {
        let (_sync_temp, folder, _cache_temp, mut cache, config) = setup_env();

        let clip1_rel = write_history_text(
            &folder,
            &config,
            "first clip content",
            BASE_TS_MS,
            SidecarOption::Disabled,
        );
        let clip2_rel = write_history_text(
            &folder,
            &config,
            "second clip content",
            BASE_TS_MS + 1000,
            SidecarOption::Enabled(ClipOrigin {
                source_app: Some("com.apple.Terminal".to_owned()),
                source_app_name: Some("Terminal".to_owned()),
                device: Some("MacBook".to_owned()),
            }),
        );

        let group = create_snippet_group(
            &folder,
            &CreateSnippetGroupRequest {
                name: "Dev Commands".to_owned(),
                order: Some(1),
                enabled: true,
            },
        )
        .expect("create snippet group");
        let snippet = create_snippet(
            &folder,
            &CreateSnippetRequest::new(&group.id, "Git Status", "git status -sb"),
        )
        .expect("create snippet");

        let report1 = cache
            .reconcile(&folder, &config)
            .expect("initial reconcile");
        assert_eq!(report1.clips_added, 2);
        assert_eq!(report1.clips_updated, 0);
        assert_eq!(report1.clips_removed, 0);
        assert_eq!(report1.snippets_added, 1);
        assert_eq!(report1.snippets_removed, 0);

        // No-op reconcile skips all unchanged files.
        let report2 = cache.reconcile(&folder, &config).expect("noop reconcile");
        assert_eq!(report2.clips_added, 0);
        assert_eq!(report2.clips_updated, 0);
        assert_eq!(report2.clips_removed, 0);
        assert_eq!(report2.clips_unchanged, 2);
        assert_eq!(report2.snippets_added, 0);
        assert_eq!(report2.snippets_updated, 0);
        assert_eq!(report2.snippets_removed, 0);
        assert_eq!(report2.snippets_unchanged, 1);

        // Add a manual file, modify clip1 content (change size + mtime), and remove clip2's sidecar.
        let manual_rel = "history/manual_note.md";
        atomic_write(
            &folder.root().join(manual_rel),
            b"manual markdown note for testing",
        )
        .expect("write manual clip");
        atomic_write(
            &folder.root().join(&clip1_rel),
            b"first clip content updated with extra text",
        )
        .expect("modify clip1");
        let clip2_sidecar =
            sidecar_path_for(&folder.root().join(&clip2_rel)).expect("derive clip2 sidecar");
        fs::remove_file(&clip2_sidecar).expect("remove clip2 sidecar");

        // Also update snippet body and add a second snippet.
        let _updated_snip = update_snippet(
            &folder,
            &snippet.summary.relative_path,
            &UpdateSnippetRequest {
                body: Some("git status --short --branch".to_owned()),
                ..UpdateSnippetRequest::new()
            },
        )
        .expect("update snippet");
        let snippet2 = create_snippet(
            &folder,
            &CreateSnippetRequest::new(&group.id, "Docker PS", "docker ps -a"),
        )
        .expect("create snippet2");

        let report3 = cache.reconcile(&folder, &config).expect("diff reconcile");
        assert_eq!(report3.clips_added, 1);
        assert_eq!(report3.clips_updated, 2);
        assert_eq!(report3.clips_removed, 0);
        assert_eq!(report3.clips_unchanged, 0);
        assert_eq!(report3.snippets_added, 1);
        assert_eq!(report3.snippets_updated, 1);
        assert_eq!(report3.snippets_removed, 0);

        // Attach a new sidecar to clip1, disable group via _folder.toml, and delete manual_rel + snippet2.
        write_sidecar(
            &folder.root().join(&clip1_rel),
            &SidecarMetadata {
                schema: SidecarMetadata::CURRENT_SCHEMA,
                created_at_ms: BASE_TS_MS,
                source_app: Some("com.microsoft.VSCode".to_owned()),
                source_app_name: Some("VS Code".to_owned()),
                device: Some("Studio".to_owned()),
            },
        )
        .expect("write clip1 sidecar");
        fs::remove_file(folder.root().join(manual_rel)).expect("delete manual clip");
        delete_snippet(&folder, &snippet2.summary.relative_path).expect("delete snippet2");
        update_snippet_group(
            &folder,
            &group.id,
            &UpdateSnippetGroupRequest {
                name: Some("Dev Renamed".to_owned()),
                order: OrderUpdate::Keep,
                enabled: Some(false),
            },
        )
        .expect("disable group");

        let report4 = cache
            .reconcile(&folder, &config)
            .expect("delete and meta reconcile");
        assert_eq!(report4.clips_added, 0);
        assert_eq!(report4.clips_updated, 1);
        assert_eq!(report4.clips_removed, 1);
        assert_eq!(report4.clips_unchanged, 1);
        assert_eq!(report4.snippets_removed, 1);

        // Disabled snippet should be excluded from search.
        let search_res = cache
            .search(
                "branch",
                SearchOptions::with_scope(SearchScope::ClipsAndSnippets),
            )
            .expect("search disabled snippet");
        assert!(search_res.snippets.is_empty());

        let loaded = cache
            .load_clip_text(&folder, &config, &clip1_rel)
            .expect("load updated clip1");
        assert_eq!(loaded, "first clip content updated with extra text");
    }

    #[test]
    fn failed_files_are_not_tracked_as_indexed_and_conflict_folder_meta_triggers_warning() {
        let (_sync_temp, folder, _cache_temp, mut cache, config) = setup_env();

        let valid_rel = write_history_text(
            &folder,
            &config,
            "valid clip",
            BASE_TS_MS,
            SidecarOption::Disabled,
        );
        let invalid_rel = "history/bad_utf8.txt";
        fs::write(folder.root().join(invalid_rel), [0xff, 0xfe, 0xfd]).expect("write bad utf8");

        let report1 = cache
            .reconcile(&folder, &config)
            .expect("reconcile with invalid clip");
        assert_eq!(report1.clips_added, 1);
        assert_eq!(report1.warnings.len(), 1);
        assert_eq!(report1.warnings[0].kind, ReconcileWarningKind::InvalidUtf8);

        // Subsequent reconcile without fixing bad_utf8 must still report the warning and must NOT
        // count the failed file as clips_unchanged.
        let report2 = cache
            .reconcile(&folder, &config)
            .expect("second reconcile with invalid clip");
        assert_eq!(report2.clips_unchanged, 1);
        assert_eq!(report2.warnings.len(), 1);
        assert_eq!(report2.warnings[0].relative_path, invalid_rel);

        // Removing the unindexed broken file must not inflate clips_removed.
        fs::remove_file(folder.root().join(invalid_rel)).expect("remove bad utf8");
        let report3 = cache
            .reconcile(&folder, &config)
            .expect("reconcile after removing invalid clip");
        assert_eq!(report3.clips_removed, 0);
        assert_eq!(report3.clips_unchanged, 1);
        assert!(report3.warnings.is_empty());

        // Corrupting an existing indexed clip removes it from index and increments clips_removed.
        fs::write(folder.root().join(&valid_rel), [0xff, 0xfe]).expect("corrupt valid clip");
        let report4 = cache
            .reconcile(&folder, &config)
            .expect("reconcile after corrupting existing clip");
        assert_eq!(report4.clips_removed, 1);
        assert_eq!(report4.warnings.len(), 1);

        // Creating a _folder.sync-conflict-*.toml must trigger snippets_dirty and ConflictSnippet.
        let group = create_snippet_group(
            &folder,
            &CreateSnippetGroupRequest {
                name: "ConflictGroup".to_owned(),
                order: Some(1),
                enabled: true,
            },
        )
        .expect("create group");
        create_snippet(
            &folder,
            &CreateSnippetRequest::new(&group.id, "Cmd", "echo ok"),
        )
        .expect("create snippet");
        cache
            .reconcile(&folder, &config)
            .expect("baseline snippet reconcile");

        let conflict_meta = folder
            .root()
            .join(&group.id)
            .join("_folder.sync-conflict-20261215-120000-ABCDEFG.toml");
        fs::write(&conflict_meta, "schema = 1\nname = \"Conflict\"\n")
            .expect("write conflict meta");

        let report5 = cache
            .reconcile(&folder, &config)
            .expect("reconcile conflict folder meta");
        assert!(report5
            .warnings
            .iter()
            .any(|w| w.kind == ReconcileWarningKind::ConflictSnippet));
    }

    #[test]
    fn reconcile_1000_unchanged_clips_is_fast_and_skips_all() {
        let (_sync_temp, folder, _cache_temp, mut cache, config) = setup_env();

        let day_dir = folder.history_dir().join("2026-12-15");
        fs::create_dir_all(&day_dir).expect("create day dir");
        for idx in 0..1000usize {
            let content = format!("benchmark clip payload #{idx:04}");
            let hash = crate::clip::blake3_hex(content.as_bytes());
            let sec = idx / 1000;
            let ms = idx % 1000;
            let filename = format!("0100{sec:02}{ms:03}_{}.txt", &hash[..8]);
            fs::write(day_dir.join(filename), content.as_bytes()).expect("write bench clip");
        }

        let initial = cache
            .reconcile(&folder, &config)
            .expect("initial 1000 reconcile");
        assert_eq!(initial.clips_added, 1000);
        assert_eq!(initial.clips_removed, 0);

        let start = Instant::now();
        let noop = cache
            .reconcile(&folder, &config)
            .expect("noop 1000 reconcile");
        let elapsed = start.elapsed();

        assert_eq!(noop.clips_added, 0);
        assert_eq!(noop.clips_updated, 0);
        assert_eq!(noop.clips_removed, 0);
        assert_eq!(noop.clips_unchanged, 1000);
        assert!(
            elapsed < Duration::from_secs(2),
            "1000-file no-op reconcile took unexpectedly long: {elapsed:?}"
        );
    }

    #[test]
    fn hidden_ancestor_sync_folder_works_while_ignoring_internal_dotfiles() {
        let temp = TempDir::new().expect("create temp dir");
        let hidden_root = temp.path().join(".config/foldclip");
        let cache_temp = TempDir::new().expect("create cache temp dir");

        let folder = SyncFolder::init(&hidden_root).expect("init hidden ancestor sync folder");
        let mut cache = LocalCache::open(&folder, cache_temp.path()).expect("open cache");
        let config = SyncConfig::default();

        let hist_rel = write_history_text(
            &folder,
            &config,
            "隐藏目录测试内容 hidden ancestor clip",
            BASE_TS_MS,
            SidecarOption::Disabled,
        );
        let to_pin = write_history_text(
            &folder,
            &config,
            "置顶条目内容 pinned secret",
            BASE_TS_MS + 1000,
            SidecarOption::Disabled,
        );
        pin_clip(&folder, &config, Path::new(&to_pin)).expect("pin clip");

        let group = create_snippet_group(
            &folder,
            &CreateSnippetGroupRequest {
                name: "常用".to_owned(),
                order: Some(1),
                enabled: true,
            },
        )
        .expect("create group");
        create_snippet(
            &folder,
            &CreateSnippetRequest::new(&group.id, "打招呼", "你好，这是隐藏祖先目录片段"),
        )
        .expect("create snippet");

        fs::write(folder.history_dir().join(".DS_Store"), b"junk").expect("write .DS_Store");
        fs::write(
            folder.history_dir().join(".foldclip-tmp-1234"),
            b"temp file",
        )
        .expect("write tmp file");

        let report = cache
            .reconcile(&folder, &config)
            .expect("reconcile under .config/foldclip");
        assert_eq!(report.clips_added, 2);
        assert_eq!(report.snippets_added, 1);

        let overview = cache
            .query_history_overview(&config.display)
            .expect("query overview");
        assert_eq!(overview.pinned.len(), 1);
        assert_eq!(overview.visible_history.len(), 1);
        assert_eq!(overview.visible_history[0].relative_path, hist_rel);

        let search = cache
            .search(
                "隐藏",
                SearchOptions::with_scope(SearchScope::ClipsAndSnippets),
            )
            .expect("search under hidden ancestor");
        assert_eq!(search.clips.len(), 1);
        assert_eq!(search.snippets.len(), 1);
    }

    #[test]
    fn large_text_over_2mb_indexes_only_first_64kb_and_lazy_loads_full_text() {
        let (_sync_temp, folder, _cache_temp, mut cache, config) = setup_env();

        let head = "HEAD_NEEDLE_ALPHA ";
        let tail = " TAIL_NEEDLE_OMEGA";
        // Place a multi-byte char straddling 65536 bytes followed immediately by an ASCII marker
        // to ensure truncation freezes cleanly instead of skipping the char and appending ASCII.
        let mut payload = String::from(head);
        while payload.len() < MAX_LARGE_TEXT_INDEX_BYTES - 2 {
            payload.push('a');
        }
        payload.push('汉');
        payload.push_str("BOUNDARY_AFTER_CJK");
        while payload.len() <= (LARGE_TEXT_INDEX_THRESHOLD_BYTES as usize) + 1024 {
            payload.push_str(" filler_ascii_padding_0123456789 ");
        }
        payload.push_str(tail);

        let rel = write_history_text(
            &folder,
            &config,
            &payload,
            BASE_TS_MS,
            SidecarOption::Disabled,
        );

        let report = cache
            .reconcile(&folder, &config)
            .expect("reconcile large text");
        assert_eq!(report.clips_added, 1);
        assert!(report.warnings.is_empty());

        let overview = cache
            .query_history_overview(&config.display)
            .expect("query overview");
        assert_eq!(overview.visible_history.len(), 1);
        assert!(overview.visible_history[0].preview_text.len() <= 512);
        assert!(overview.visible_history[0].preview_text.starts_with(head));

        let head_hit = cache
            .search("HEAD_NEEDLE_ALPHA", SearchOptions::new())
            .expect("search head");
        assert_eq!(head_hit.clips.len(), 1);

        let boundary_hit = cache
            .search("BOUNDARY_AFTER_CJK", SearchOptions::new())
            .expect("search boundary");
        assert!(
            boundary_hit.clips.is_empty(),
            "ASCII right after a truncated multi-byte boundary must not be concatenated into FTS"
        );

        let tail_hit = cache
            .search("TAIL_NEEDLE_OMEGA", SearchOptions::new())
            .expect("search tail");
        assert!(
            tail_hit.clips.is_empty(),
            "text past 64 KiB in > 2 MiB clip must not be indexed"
        );

        let full = cache
            .load_clip_text(&folder, &config, &rel)
            .expect("lazy load full text");
        assert_eq!(full.len(), payload.len());
        assert!(full.ends_with(tail));

        let mut strict_config = config.clone();
        strict_config.history.max_text_size_mb = 1;
        let err_too_large = cache
            .load_clip_text(&folder, &strict_config, &rel)
            .expect_err("reject oversized lazy load");
        assert!(matches!(
            err_too_large,
            FoldclipError::PayloadTooLarge {
                kind: ClipKind::Text,
                ..
            }
        ));
    }

    #[test]
    fn fold_group_pagination_and_pinned_separation() {
        let (_sync_temp, folder, _cache_temp, mut cache, config) = setup_env();

        for i in 0..2i64 {
            let rel = write_history_text(
                &folder,
                &config,
                &format!("pinned item {i}"),
                BASE_TS_MS + i * 1000,
                SidecarOption::Disabled,
            );
            pin_clip(&folder, &config, Path::new(&rel)).expect("pin clip");
        }

        for i in 0..25i64 {
            write_history_text(
                &folder,
                &config,
                &format!("history item #{i:02}"),
                BASE_TS_MS + 10_000 + i * 1000,
                SidecarOption::Disabled,
            );
        }

        cache.reconcile(&folder, &config).expect("reconcile");

        let overview = cache
            .query_history_overview(&config.display)
            .expect("overview");
        assert_eq!(overview.pinned.len(), 2);
        assert_eq!(overview.total_history_count, 25);
        assert_eq!(overview.visible_history.len(), 10);
        assert_eq!(overview.visible_history[0].preview_text, "history item #24");
        assert_eq!(overview.visible_history[9].preview_text, "history item #15");
        assert_eq!(
            overview.fold_groups,
            vec![
                FoldGroup {
                    index: 0,
                    start_rank: 11,
                    end_rank: 20,
                    count: 10,
                },
                FoldGroup {
                    index: 1,
                    start_rank: 21,
                    end_rank: 25,
                    count: 5,
                },
            ]
        );

        let group0 = cache
            .query_fold_group_clips(&config.display, 0)
            .expect("fold group 0");
        assert_eq!(group0.len(), 10);
        assert_eq!(group0[0].preview_text, "history item #14");
        assert_eq!(group0[9].preview_text, "history item #05");

        let group1 = cache
            .query_fold_group_clips(&config.display, 1)
            .expect("fold group 1");
        assert_eq!(group1.len(), 5);
        assert_eq!(group1[0].preview_text, "history item #04");
        assert_eq!(group1[4].preview_text, "history item #00");

        let out_of_range = cache
            .query_fold_group_clips(&config.display, 2)
            .expect("out of range fold group");
        assert!(out_of_range.is_empty());

        let custom = DisplayConfig {
            default_visible_history: 5,
            fold_group_size: 7,
        };
        let custom_overview = cache
            .query_history_overview(&custom)
            .expect("custom overview");
        assert_eq!(custom_overview.visible_history.len(), 5);
        assert_eq!(custom_overview.fold_groups.len(), 3);
        assert_eq!(custom_overview.fold_groups[0].start_rank, 6);
        assert_eq!(custom_overview.fold_groups[0].end_rank, 12);
        assert_eq!(custom_overview.fold_groups[2].start_rank, 20);
        assert_eq!(custom_overview.fold_groups[2].end_rank, 25);

        let invalid_display = DisplayConfig {
            default_visible_history: 10,
            fold_group_size: 0,
        };
        assert!(matches!(
            cache.query_history_overview(&invalid_display),
            Err(FoldclipError::InvalidConfig(_))
        ));
    }

    #[test]
    fn hybrid_cjk_and_english_search_covers_short_long_mixed_and_snippets() {
        let (_sync_temp, folder, _cache_temp, mut cache, config) = setup_env();

        write_history_text(
            &folder,
            &config,
            "Rust FTS5 中英文搜索 100% pass_check",
            BASE_TS_MS,
            SidecarOption::Enabled(ClipOrigin {
                source_app: Some("com.apple.Terminal".to_owned()),
                source_app_name: Some("iTerm2".to_owned()),
                device: Some("MacStudio".to_owned()),
            }),
        );
        write_history_text(
            &folder,
            &config,
            "使用 kubectl 查看 pod 日志",
            BASE_TS_MS + 1000,
            SidecarOption::Disabled,
        );
        let pinned_rel = write_history_text(
            &folder,
            &config,
            "密码 token 备忘",
            BASE_TS_MS + 2000,
            SidecarOption::Disabled,
        );
        pin_clip(&folder, &config, Path::new(&pinned_rel)).expect("pin clip");

        let group = create_snippet_group(
            &folder,
            &CreateSnippetGroupRequest {
                name: "运维命令".to_owned(),
                order: Some(1),
                enabled: true,
            },
        )
        .expect("create group");
        create_snippet(
            &folder,
            &CreateSnippetRequest::new(&group.id, "查看日志", "docker logs -f app"),
        )
        .expect("create snippet 1");
        create_snippet(
            &folder,
            &CreateSnippetRequest::new(&group.id, "其他命令", "systemctl restart nginx # 查看状态"),
        )
        .expect("create snippet 2");

        cache.reconcile(&folder, &config).expect("reconcile");

        let res_1cjk = cache
            .search("密", SearchOptions::new())
            .expect("1 CJK char");
        assert_eq!(res_1cjk.clips.len(), 1);
        assert_eq!(res_1cjk.clips[0].zone, ClipZone::Pinned);

        let res_2cjk = cache
            .search(
                "日志",
                SearchOptions::with_scope(SearchScope::ClipsAndSnippets),
            )
            .expect("2 CJK chars");
        assert_eq!(res_2cjk.clips.len(), 1);
        assert_eq!(res_2cjk.snippets.len(), 1);
        assert_eq!(res_2cjk.snippets[0].title, "查看日志");

        let res_2en = cache
            .search(
                "go",
                SearchOptions::with_scope(SearchScope::ClipsAndSnippets),
            )
            .expect("2 ASCII chars");
        assert!(res_2en.clips.is_empty());
        assert!(res_2en.snippets.is_empty());

        let res_2en_hit = cache
            .search("-f", SearchOptions::with_scope(SearchScope::SnippetsOnly))
            .expect("2 ASCII hit");
        assert_eq!(res_2en_hit.snippets.len(), 1);

        let res_3en = cache
            .search("kubectl", SearchOptions::new())
            .expect("3+ ASCII");
        assert_eq!(res_3en.clips.len(), 1);

        let res_3cjk = cache
            .search("中英文", SearchOptions::new())
            .expect("3+ CJK");
        assert_eq!(res_3cjk.clips.len(), 1);

        let res_mixed = cache
            .search("FTS5 搜 100% pass_check", SearchOptions::new())
            .expect("mixed terms");
        assert_eq!(res_mixed.clips.len(), 1);

        let res_origin = cache
            .search("iTerm2", SearchOptions::new())
            .expect("search source_app_name");
        assert_eq!(res_origin.clips.len(), 1);

        let res_title_rank = cache
            .search("查看", SearchOptions::with_scope(SearchScope::SnippetsOnly))
            .expect("title priority");
        assert_eq!(res_title_rank.snippets.len(), 2);
        assert_eq!(res_title_rank.snippets[0].title, "查看日志");

        let empty = cache
            .search("   ", SearchOptions::new())
            .expect("empty query");
        assert!(empty.clips.is_empty());
        assert!(empty.snippets.is_empty());

        let stats = cache.stats().expect("stats");
        assert_eq!(stats.history_count, 2);
        assert_eq!(stats.pinned_count, 1);
        assert_eq!(stats.snippet_group_count, 1);
        assert_eq!(stats.snippet_count, 2);
        assert!(stats.total_bytes > 0);
        cache.shrink_memory().expect("shrink memory");
    }
}
