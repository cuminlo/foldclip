//! High-level stateful engine coordinating `SyncFolder`, `LocalCache`, `FileWatcher`, and
//! [`CoreEventListener`] across native clients and CLI consumers.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::clip::{
    current_utc_millis, delete_clip as delete_sync_clip, load_clip_image, load_clip_text,
    pin_clip as pin_sync_clip, promote_history_clip as promote_sync_history_clip,
    to_posix_relative_path, unpin_clip as unpin_sync_clip, write_image_history_clip,
    write_text_history_clip, ClipWriteOutcome, MovedClip, PromoteClipOutcome, WriteClipOptions,
};
use crate::config::{ConfigLoadResult, SyncConfig};
use crate::error::FoldclipError;
use crate::event::{
    emit_config_warnings, emit_sync_auto_copy_candidate, emit_zone_changes, CoreEvent,
    CoreEventListener,
};
use crate::external_import::{ExternalImportReport, ExternalImportRequest, ExternalImportSession};
use crate::local_cache::{
    is_local_file_clip_path, run_gc_split, ClearHistoryReport, GcReport, HistoryOverview,
    LocalCache, ReconcileReport, SearchOptions, SearchResults,
};
use crate::model::{ClipSummary, Snippet, SnippetGroup, SnippetSummary, SyncFolderStats};
use crate::sidecar::sidecar_path_for;
use crate::snippet::{
    create_snippet, create_snippet_group, delete_snippet, delete_snippet_group,
    list_snippet_groups, list_snippets, move_snippet, move_snippet_group, read_snippet,
    update_snippet, update_snippet_group, CreateSnippetGroupRequest, CreateSnippetRequest,
    SnippetGroupMove, SnippetMove, UpdateSnippetGroupRequest, UpdateSnippetRequest,
};
use crate::sync_folder::SyncFolder;
use crate::watcher::FileWatcher;

/// Long-lived core engine owning `Sync Folder`, `Local Cache`, and the background `FileWatcher`.
///
/// Centralizes clip/snippet routing, unified `SelfWriteGuard` registration (after cache commits),
/// history GC accounting, and event emission so FFI and CLI layers remain thin adapters.
pub struct FoldclipEngine {
    folder: SyncFolder,
    cache_dir: PathBuf,
    listener: Arc<dyn CoreEventListener>,
    cache: Arc<Mutex<LocalCache>>,
    watcher: Arc<FileWatcher>,
}

fn absolute_open_path(label: &str, path: &Path) -> Result<PathBuf, FoldclipError> {
    if path.as_os_str().is_empty() {
        return Err(FoldclipError::InvalidPath(format!(
            "{label} path cannot be empty"
        )));
    }
    std::path::absolute(path)
        .map_err(|err| FoldclipError::InvalidPath(format!("{label} path is invalid: {err}")))
}

impl FoldclipEngine {
    /// Opens (initializing if needed) the `Sync Folder`, opens `Local Cache` under `cache_dir`
    /// (which must live outside `Sync Folder`), runs an initial `Reconcile`, and starts watching.
    ///
    /// Initial zone events and `config.toml` warnings reach `listener` before this returns.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidPath`] if `sync_folder` or `cache_dir` is empty/invalid or
    /// `cache_dir` resides inside `sync_folder`, [`FoldclipError::Io`] on directory creation or
    /// watcher startup failures, or [`FoldclipError::LocalCache`] on SQLite failures.
    pub fn open(
        sync_folder: impl AsRef<Path>,
        cache_dir: impl AsRef<Path>,
        listener: Arc<dyn CoreEventListener>,
    ) -> Result<Self, FoldclipError> {
        let sync_folder = absolute_open_path("sync folder", sync_folder.as_ref())?;
        let cache_dir = absolute_open_path("local cache directory", cache_dir.as_ref())?;
        let folder = SyncFolder::init(&sync_folder)?;
        let cache = LocalCache::open(&folder, &cache_dir)?;
        let watcher = Arc::new(FileWatcher::start(
            folder.clone(),
            cache,
            Arc::clone(&listener),
        )?);
        let cache = watcher.cache();
        Ok(Self {
            folder,
            cache_dir,
            listener,
            cache,
            watcher,
        })
    }

    /// Returns the absolute root path of the managed `Sync Folder`.
    #[must_use]
    pub fn sync_folder_path(&self) -> &Path {
        self.folder.root()
    }

    /// Returns the absolute path of the managed `Local Cache` directory.
    #[must_use]
    pub fn cache_dir_path(&self) -> &Path {
        &self.cache_dir
    }

    /// Returns a shared reference to the underlying `SyncFolder`.
    #[must_use]
    pub fn folder(&self) -> &SyncFolder {
        &self.folder
    }

    /// Returns a shared handle to the `Local Cache`.
    #[must_use]
    pub fn cache(&self) -> &Arc<Mutex<LocalCache>> {
        &self.cache
    }

    /// Returns a shared handle to the `FileWatcher`.
    #[must_use]
    pub fn watcher(&self) -> &Arc<FileWatcher> {
        &self.watcher
    }

    /// Returns pinned clips, the visible history window, and collapsed `Fold Group` ranges.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidConfig`] if `display.fold_group_size` is `0`, or a
    /// config / [`FoldclipError::LocalCache`] error if the config or cache cannot be read.
    pub fn history_overview(&self) -> Result<HistoryOverview, FoldclipError> {
        let config = self.load_config()?;
        let cache = self.lock_cache();
        cache.query_history_overview(&config.display)
    }

    /// Returns the clips belonging to one `Fold Group`.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidConfig`] if `display.fold_group_size` is `0`, or a
    /// config / [`FoldclipError::LocalCache`] error if the config or cache cannot be read.
    pub fn fold_group_clips(&self, group_index: usize) -> Result<Vec<ClipSummary>, FoldclipError> {
        let config = self.load_config()?;
        let cache = self.lock_cache();
        cache.query_fold_group_clips(&config.display, group_index)
    }

    /// Returns every `History Clip` summary, newest first, without `Fold Group` folding.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::LocalCache`] if the cache cannot be queried.
    pub fn all_history_clips(&self) -> Result<Vec<ClipSummary>, FoldclipError> {
        self.lock_cache().all_history_clips()
    }

    /// Searches clips and/or snippets in `Local Cache`.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::LocalCache`] if the search index cannot be queried.
    pub fn search(
        &self,
        query: &str,
        options: SearchOptions,
    ) -> Result<SearchResults, FoldclipError> {
        self.lock_cache().search(query, options)
    }

    /// Lazily loads the full UTF-8 text of a `Clip` from the `Sync Folder`.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::NotFound`] if missing, [`FoldclipError::PayloadTooLarge`] beyond
    /// `history.max_text_size_mb`, or [`FoldclipError::InvalidUtf8`] if invalid UTF-8.
    pub fn load_clip_text(&self, relative_path: &str) -> Result<String, FoldclipError> {
        let config = self.load_config()?;
        load_clip_text(&self.folder, &config, relative_path)
    }

    /// Lazily loads the full original image bytes of a `Clip` from the `Sync Folder`.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidPath`], [`FoldclipError::NotFound`],
    /// [`FoldclipError::PayloadTooLarge`], or [`FoldclipError::InvalidImage`].
    pub fn load_clip_image(&self, relative_path: &str) -> Result<Vec<u8>, FoldclipError> {
        let config = self.load_config()?;
        load_clip_image(&self.folder, &config, relative_path)
    }

    /// Lazily loads the ordered local file paths of a local-only `File Clip`.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidPath`], [`FoldclipError::NotFound`], or
    /// [`FoldclipError::LocalCache`].
    pub fn load_clip_file_paths(&self, relative_path: &str) -> Result<Vec<String>, FoldclipError> {
        self.lock_cache().load_file_clip_paths(relative_path)
    }

    /// Returns indexed item counts and total payload bytes.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::LocalCache`] if the cache cannot be queried.
    pub fn stats(&self) -> Result<SyncFolderStats, FoldclipError> {
        self.lock_cache().stats()
    }

    /// Returns the absolute path of a cached thumbnail if it already exists on disk.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidInput`] if `hash` is not a valid hex digest.
    pub fn thumbnail_path(&self, hash: &str) -> Result<Option<PathBuf>, FoldclipError> {
        let path = self.lock_cache().thumbnail_path(hash)?;
        Ok(path.exists().then_some(path))
    }

    /// Loads `<Sync Folder>/config.toml` with per-field fallbacks and warnings.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::Io`] if reading `config.toml` fails.
    pub fn config(&self) -> Result<ConfigLoadResult, FoldclipError> {
        SyncConfig::load_from_folder(self.folder.root())
    }

    /// Validates and saves `config.toml`, returning the reloaded snapshot.
    ///
    /// Deliberately does not register `config.toml` as a self-write so the watcher reloads its
    /// effective config automatically.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidConfig`], [`FoldclipError::ConfigSerialize`], or
    /// [`FoldclipError::Io`].
    pub fn update_config(&self, config: &SyncConfig) -> Result<ConfigLoadResult, FoldclipError> {
        config.save_to_folder(self.folder.root())?;
        self.config()
    }

    /// Stops and joins the background file watcher thread. Idempotent.
    pub fn close(&self) {
        self.watcher.stop();
    }

    /// Re-scans the `Sync Folder` synchronously into `Local Cache` and emits config warnings and
    /// zone-change events.
    ///
    /// # Errors
    ///
    /// Returns config, [`FoldclipError::Io`], or [`FoldclipError::LocalCache`] errors.
    pub fn reconcile(&self) -> Result<(), FoldclipError> {
        let loaded = SyncConfig::load_from_folder(self.folder.root())?;
        emit_config_warnings(self.listener.as_ref(), &loaded.warnings);
        let (report, sync_auto_copy) = {
            let mut cache = self.lock_cache();
            let (report, added_history_paths) =
                cache.reconcile_collecting_history_additions(&self.folder, &loaded.config)?;
            let candidate = cache.sync_auto_copy_candidate(&added_history_paths)?;
            (report, candidate)
        };
        self.watcher.note_reconcile_completed();
        emit_zone_changes(self.listener.as_ref(), &report);
        emit_sync_auto_copy_candidate(self.listener.as_ref(), sync_auto_copy.as_ref());
        Ok(())
    }

    /// Enqueues a non-blocking background `Reconcile` on the watcher's single-flight queue.
    pub fn request_reconcile(&self) {
        self.watcher.request_reconcile();
    }

    /// Runs `History Clip` garbage collection now and emits `HistoryChanged` for removed clips.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidConfig`], [`FoldclipError::Io`], or
    /// [`FoldclipError::LocalCache`].
    pub fn run_gc(&self) -> Result<GcReport, FoldclipError> {
        self.watcher.run_gc()
    }

    /// Releases SQLite page cache and prepared statement buffers.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::LocalCache`] if SQLite rejects `PRAGMA shrink_memory`.
    pub fn trim_memory(&self) -> Result<(), FoldclipError> {
        self.lock_cache().trim_memory()
    }

    /// Writes a text clip (deduplicated against history and pinned clips), reconciles `Local Cache`,
    /// registers self-writes/deletions, and emits `HistoryChanged`.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::PayloadTooLarge`], [`FoldclipError::InvalidTimestamp`],
    /// [`FoldclipError::Io`], or [`FoldclipError::LocalCache`].
    pub fn write_text_clip(
        &self,
        text: &str,
        options: &WriteClipOptions,
    ) -> Result<ClipWriteOutcome, FoldclipError> {
        let config = self.load_config()?;
        let outcome = write_text_history_clip(&self.folder, &config, text, options)?;
        self.finish_write(&config, &outcome)?;
        Ok(outcome)
    }

    /// Writes an image clip (PNG / JPEG / WebP / GIF), reconciles `Local Cache`, registers
    /// self-writes/deletions, and emits `HistoryChanged`.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidImage`], [`FoldclipError::PayloadTooLarge`],
    /// [`FoldclipError::InvalidTimestamp`], [`FoldclipError::Io`], or
    /// [`FoldclipError::LocalCache`].
    pub fn write_image_clip(
        &self,
        bytes: &[u8],
        options: &WriteClipOptions,
    ) -> Result<ClipWriteOutcome, FoldclipError> {
        let config = self.load_config()?;
        let outcome = write_image_history_clip(&self.folder, &config, bytes, options)?;
        self.finish_write(&config, &outcome)?;
        Ok(outcome)
    }

    /// Writes a local-only `File Clip` into `Local Cache`, advances the GC counter on newly added
    /// entries, and emits `HistoryChanged`.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidInput`], [`FoldclipError::InvalidTimestamp`], or
    /// [`FoldclipError::LocalCache`].
    pub fn write_file_clip(
        &self,
        paths: &[String],
        options: &WriteClipOptions,
    ) -> Result<ClipWriteOutcome, FoldclipError> {
        let written = self.lock_cache().write_file_clip(paths, options)?;
        let is_new = written.replaced_paths.is_empty();
        if is_new {
            self.watcher.note_history_clip_added();
        }
        let event = if is_new {
            CoreEvent::HistoryChanged {
                added: 1,
                updated: 0,
                removed: 0,
            }
        } else {
            CoreEvent::HistoryChanged {
                added: 0,
                updated: 1,
                removed: 0,
            }
        };
        self.listener.on_event(event);
        Ok(ClipWriteOutcome::Written(written))
    }

    /// Moves a `History Clip` into `pinned/`; rejects local-only `File Clip` entries.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidInput`] for local `File Clip` entries,
    /// [`FoldclipError::NotFound`] if missing, or [`FoldclipError::Io`] /
    /// [`FoldclipError::LocalCache`] on failures.
    pub fn pin_clip(&self, relative_path: &str) -> Result<MovedClip, FoldclipError> {
        if is_local_file_clip_path(relative_path) {
            return Err(FoldclipError::InvalidInput(
                "local-only file clips cannot be pinned".to_owned(),
            ));
        }
        let config = self.load_config()?;
        let moved = pin_sync_clip(&self.folder, &config, Path::new(relative_path))?;
        self.finish_moved_clip(&config, &moved, true)?;
        Ok(moved)
    }

    /// Moves a `Pinned Clip` back into `history/`; rejects local-only `File Clip` entries.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidInput`] for local `File Clip` entries,
    /// [`FoldclipError::NotFound`] if missing, or [`FoldclipError::Io`] /
    /// [`FoldclipError::LocalCache`] on failures.
    pub fn unpin_clip(&self, relative_path: &str) -> Result<MovedClip, FoldclipError> {
        if is_local_file_clip_path(relative_path) {
            return Err(FoldclipError::InvalidInput(
                "local-only file clips cannot be unpinned".to_owned(),
            ));
        }
        let config = self.load_config()?;
        let moved = unpin_sync_clip(&self.folder, &config, Path::new(relative_path))?;
        self.finish_moved_clip(&config, &moved, false)?;
        Ok(moved)
    }

    /// Deletes a clip (local `File Clip` or `Sync Folder` clip + optional `Sidecar`), reconciles
    /// `Local Cache`, registers self-deletions, and emits zone changes.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidPath`], [`FoldclipError::NotFound`], [`FoldclipError::Io`],
    /// or [`FoldclipError::LocalCache`].
    pub fn delete_clip(&self, relative_path: &str) -> Result<(), FoldclipError> {
        if is_local_file_clip_path(relative_path) {
            self.lock_cache().delete_local_file_clip(relative_path)?;
            self.listener.on_event(CoreEvent::HistoryChanged {
                added: 0,
                updated: 0,
                removed: 1,
            });
            return Ok(());
        }
        let config = self.load_config()?;
        delete_sync_clip(&self.folder, Path::new(relative_path))?;
        let report = self.reconcile_cache(&config)?;
        self.record_deleted_clip_and_sidecar(relative_path);
        emit_zone_changes(self.listener.as_ref(), &report);
        Ok(())
    }

    /// Deletes all `History Clip` entries, paired/orphan `Sidecar` files, and empty date dirs.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::Io`] or [`FoldclipError::LocalCache`].
    pub fn clear_history(&self) -> Result<ClearHistoryReport, FoldclipError> {
        self.watcher.clear_history()
    }

    /// Promotes a `History Clip` (synced or local-only `File Clip`) to the top of history.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidPath`], [`FoldclipError::NotFound`],
    /// [`FoldclipError::AlreadyExists`], [`FoldclipError::Io`], or [`FoldclipError::LocalCache`].
    pub fn promote_history_clip(
        &self,
        relative_path: &str,
    ) -> Result<PromoteClipOutcome, FoldclipError> {
        if is_local_file_clip_path(relative_path) {
            let now_ms = current_utc_millis()?;
            let outcome = self
                .lock_cache()
                .promote_local_file_clip(relative_path, now_ms)?;
            if matches!(outcome, PromoteClipOutcome::Promoted(_)) {
                self.listener.on_event(CoreEvent::HistoryChanged {
                    added: 0,
                    updated: 1,
                    removed: 0,
                });
            }
            return Ok(outcome);
        }
        let config = self.load_config()?;
        let outcome = promote_sync_history_clip(&self.folder, &config, Path::new(relative_path))?;
        if let PromoteClipOutcome::Promoted(ref moved) = outcome {
            self.finish_moved_clip(&config, moved, false)?;
        }
        Ok(outcome)
    }

    /// Creates a `Snippet Group` and reconciles `Local Cache`.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::AlreadyExists`], [`FoldclipError::InvalidInput`],
    /// [`FoldclipError::Io`], or [`FoldclipError::LocalCache`].
    pub fn create_snippet_group(
        &self,
        request: &CreateSnippetGroupRequest,
    ) -> Result<SnippetGroup, FoldclipError> {
        let group = create_snippet_group(&self.folder, request)?;
        self.finish_snippet_write(&[], &[])?;
        Ok(group)
    }

    /// Updates a `Snippet Group` and reconciles `Local Cache`.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::NotFound`], [`FoldclipError::AlreadyExists`],
    /// [`FoldclipError::Io`], or [`FoldclipError::LocalCache`].
    pub fn update_snippet_group(
        &self,
        group_id: &str,
        request: &UpdateSnippetGroupRequest,
    ) -> Result<SnippetGroup, FoldclipError> {
        let group = update_snippet_group(&self.folder, group_id, request)?;
        self.finish_snippet_write(&[], &[])?;
        Ok(group)
    }

    /// Deletes a `Snippet Group` and reconciles `Local Cache`.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::NotFound`], [`FoldclipError::Io`], or
    /// [`FoldclipError::LocalCache`].
    pub fn delete_snippet_group(&self, group_id: &str) -> Result<(), FoldclipError> {
        delete_snippet_group(&self.folder, group_id)?;
        self.finish_snippet_write(&[], &[])
    }

    /// Creates a `Snippet`, reconciles `Local Cache`, and registers the file as a self-write.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::NotFound`], [`FoldclipError::AlreadyExists`],
    /// [`FoldclipError::Io`], or [`FoldclipError::LocalCache`].
    pub fn create_snippet(&self, request: &CreateSnippetRequest) -> Result<Snippet, FoldclipError> {
        let snippet = create_snippet(&self.folder, request)?;
        self.finish_snippet_write(&[&snippet.summary.relative_path], &[])?;
        Ok(snippet)
    }

    /// Updates a `Snippet`, reconciles `Local Cache`, and registers self-writes/deletions.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::NotFound`], [`FoldclipError::AlreadyExists`],
    /// [`FoldclipError::Io`], or [`FoldclipError::LocalCache`].
    pub fn update_snippet(
        &self,
        relative_path: &str,
        request: &UpdateSnippetRequest,
    ) -> Result<Snippet, FoldclipError> {
        let snippet = update_snippet(&self.folder, relative_path, request)?;
        let deleted = if snippet.summary.relative_path != relative_path {
            vec![relative_path]
        } else {
            Vec::new()
        };
        self.finish_snippet_write(&[&snippet.summary.relative_path], &deleted)?;
        Ok(snippet)
    }

    /// Deletes a `Snippet`, reconciles `Local Cache`, and registers its path as a self-deletion.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::NotFound`], [`FoldclipError::Io`], or
    /// [`FoldclipError::LocalCache`].
    pub fn delete_snippet(&self, relative_path: &str) -> Result<(), FoldclipError> {
        delete_snippet(&self.folder, relative_path)?;
        self.finish_snippet_write(&[], &[relative_path])
    }

    /// Lists all `Snippet Group` entries in display order.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::Io`] or [`FoldclipError::InvalidPath`].
    pub fn list_snippet_groups(&self) -> Result<Vec<SnippetGroup>, FoldclipError> {
        list_snippet_groups(&self.folder)
    }

    /// Lists all `Snippet` entries with bodies in display order.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::Io`] or [`FoldclipError::InvalidPath`].
    pub fn list_snippets(&self) -> Result<Vec<Snippet>, FoldclipError> {
        list_snippets(&self.folder)
    }

    /// Lists enabled `Snippet Group` entries from `Local Cache`.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::LocalCache`] on SQLite failures.
    pub fn list_enabled_snippet_groups(&self) -> Result<Vec<SnippetGroup>, FoldclipError> {
        self.lock_cache().query_enabled_snippet_groups()
    }

    /// Lists enabled `SnippetSummary` entries from `Local Cache`.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::LocalCache`] on SQLite failures.
    pub fn list_enabled_snippet_summaries(&self) -> Result<Vec<SnippetSummary>, FoldclipError> {
        self.lock_cache().query_enabled_snippet_summaries()
    }

    /// Lists every `SnippetSummary` (enabled and disabled) from `Local Cache`, without bodies.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::LocalCache`] on SQLite failures.
    pub fn list_snippet_summaries(&self) -> Result<Vec<SnippetSummary>, FoldclipError> {
        self.lock_cache().query_snippet_summaries()
    }

    /// Moves a `Snippet` within its group using core-owned ordering rules.
    ///
    /// # Errors
    ///
    /// Returns validation, filesystem, or reconciliation errors from the snippet layer.
    pub fn move_snippet(&self, request: &SnippetMove) -> Result<(), FoldclipError> {
        let outcome = move_snippet(&self.folder, request)?;
        let written: Vec<&str> = outcome
            .written_relative_paths
            .iter()
            .map(String::as_str)
            .collect();
        let deleted: Vec<&str> = outcome
            .deleted_relative_paths
            .iter()
            .map(String::as_str)
            .collect();
        self.finish_snippet_write(&written, &deleted)
    }

    /// Moves a `Snippet Group` within core-owned group display order.
    ///
    /// # Errors
    ///
    /// Returns validation, filesystem, or reconciliation errors from the snippet layer.
    pub fn move_snippet_group(&self, request: &SnippetGroupMove) -> Result<(), FoldclipError> {
        move_snippet_group(&self.folder, request)?;
        self.finish_snippet_write(&[], &[])
    }

    /// Reads one `Snippet` with its body.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::NotFound`], [`FoldclipError::InvalidPath`], or
    /// [`FoldclipError::Io`].
    pub fn read_snippet(&self, relative_path: &str) -> Result<Snippet, FoldclipError> {
        read_snippet(&self.folder, relative_path)
    }

    /// Opens a stateful chunked **External Import** session bound to this engine.
    ///
    /// # Errors
    ///
    /// Returns config loading errors if `config.toml` cannot be read.
    pub fn begin_external_import(&self) -> Result<ManagedExternalImportSession, FoldclipError> {
        let config = self.load_config()?;
        let core_session = ExternalImportSession::new(self.folder.clone(), config);
        Ok(ManagedExternalImportSession {
            folder: self.folder.clone(),
            listener: Arc::clone(&self.listener),
            cache: Arc::clone(&self.cache),
            watcher: Arc::clone(&self.watcher),
            state: Mutex::new(Some(core_session)),
        })
    }

    /// Imports an external batch of clips, snippet groups, and optional Clipy XML, then runs one
    /// `Reconcile` and one GC pass.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidInput`], [`FoldclipError::Io`],
    /// [`FoldclipError::WriteVerificationFailed`], or [`FoldclipError::LocalCache`].
    pub fn import_external_batch(
        &self,
        request: &ExternalImportRequest,
    ) -> Result<ExternalImportReport, FoldclipError> {
        let session = self.begin_external_import()?;
        if let Err(err) = session.import_chunk(request) {
            let _ = session.abort();
            return Err(err);
        }
        session.finish()
    }

    fn load_config(&self) -> Result<SyncConfig, FoldclipError> {
        Ok(SyncConfig::load_from_folder(self.folder.root())?.config)
    }

    fn lock_cache(&self) -> MutexGuard<'_, LocalCache> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn reconcile_cache(&self, config: &SyncConfig) -> Result<ReconcileReport, FoldclipError> {
        let report = self.lock_cache().reconcile(&self.folder, config)?;
        self.watcher.note_reconcile_completed();
        Ok(report)
    }

    fn finish_write(
        &self,
        config: &SyncConfig,
        outcome: &ClipWriteOutcome,
    ) -> Result<(), FoldclipError> {
        let report = self.reconcile_cache(config)?;
        if let ClipWriteOutcome::Written(written) = outcome {
            self.watcher.record_self_write(&written.relative_path)?;
            if let Some(sidecar) = &written.sidecar_relative_path {
                self.watcher.record_self_write(sidecar)?;
            } else if let Ok(stale_sidecar) = sidecar_path_for(Path::new(&written.relative_path)) {
                self.watcher
                    .record_self_deletion(&to_posix_relative_path(&stale_sidecar));
            }
            for replaced in &written.replaced_paths {
                self.record_deleted_clip_and_sidecar(replaced);
            }
        }
        emit_zone_changes(self.listener.as_ref(), &report);
        Ok(())
    }

    fn finish_moved_clip(
        &self,
        config: &SyncConfig,
        moved: &MovedClip,
        count_history_addition: bool,
    ) -> Result<(), FoldclipError> {
        let report = self.reconcile_cache(config)?;
        self.record_deleted_path_and_empty_parent(&moved.from_relative_path);
        if let Some(sidecar) = &moved.from_sidecar_relative_path {
            self.watcher.record_self_deletion(sidecar);
        }
        if count_history_addition {
            self.watcher.record_self_write(&moved.to_relative_path)?;
        } else {
            let _ = self
                .watcher
                .self_write_guard()
                .record_file(&self.folder, &moved.to_relative_path)?;
        }
        if let Some(sidecar) = &moved.to_sidecar_relative_path {
            let _ = self
                .watcher
                .self_write_guard()
                .record_file(&self.folder, sidecar)?;
        }
        emit_zone_changes(self.listener.as_ref(), &report);
        Ok(())
    }

    fn finish_snippet_write(
        &self,
        written_relative_paths: &[&str],
        deleted_relative_paths: &[&str],
    ) -> Result<(), FoldclipError> {
        let config = self.load_config()?;
        let report = self.reconcile_cache(&config)?;
        for relative_path in written_relative_paths {
            self.watcher.record_self_write(relative_path)?;
        }
        for relative_path in deleted_relative_paths {
            self.watcher.record_self_deletion(relative_path);
        }
        emit_zone_changes(self.listener.as_ref(), &report);
        Ok(())
    }

    fn record_deleted_clip_and_sidecar(&self, relative_path: &str) {
        self.record_deleted_path_and_empty_parent(relative_path);
        if let Ok(sidecar_rel) = sidecar_path_for(Path::new(relative_path)) {
            self.watcher
                .record_self_deletion(&to_posix_relative_path(&sidecar_rel));
        }
    }

    fn record_deleted_path_and_empty_parent(&self, relative_path: &str) {
        self.watcher.record_self_deletion(relative_path);
        if let Some(parent) = Path::new(relative_path).parent() {
            if !parent.as_os_str().is_empty() && !self.folder.root().join(parent).exists() {
                self.watcher
                    .record_self_deletion(&to_posix_relative_path(parent));
            }
        }
    }
}

/// Stateful **External Import** session coordinated with `LocalCache`, `FileWatcher`, and
/// [`CoreEventListener`].
///
/// Dropping an unfinished session never acquires the cache mutex or calls `listener`; if files
/// were already written to disk, `Drop` schedules a non-blocking background `Reconcile` instead.
pub struct ManagedExternalImportSession {
    folder: SyncFolder,
    listener: Arc<dyn CoreEventListener>,
    cache: Arc<Mutex<LocalCache>>,
    watcher: Arc<FileWatcher>,
    state: Mutex<Option<ExternalImportSession>>,
}

impl ManagedExternalImportSession {
    fn lock_state(&self) -> MutexGuard<'_, Option<ExternalImportSession>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn register_self_writes(&self, paths: &[String]) {
        let guard = self.watcher.self_write_guard();
        for relative_path in paths {
            if self.folder.root().join(relative_path).is_file() {
                let _ = guard.record_file(&self.folder, relative_path);
            } else {
                guard.record_deletion(relative_path);
            }
        }
    }

    /// Validates, deduplicates, and writes one import chunk into the `Sync Folder` without
    /// reconciling `Local Cache` yet.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidInput`] if the session has already ended or XML is
    /// malformed, or persistence/I/O errors.
    pub fn import_chunk(&self, request: &ExternalImportRequest) -> Result<(), FoldclipError> {
        let mut guard = self.lock_state();
        let Some(session) = guard.as_mut() else {
            return Err(FoldclipError::InvalidInput(
                "external import session has already ended".to_owned(),
            ));
        };

        let written_before = session.written_relative_paths().len();
        let result = session.import_chunk(request);
        let written_after = session.written_relative_paths();
        if written_after.len() > written_before {
            self.register_self_writes(&written_after[written_before..]);
        }
        result
    }

    /// Reconciles all imported entries, releases the cache lock and emits zone events, then runs
    /// split-lock GC independently.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidInput`] if already ended, or [`FoldclipError::Io`] /
    /// [`FoldclipError::LocalCache`] / [`FoldclipError::InvalidConfig`] on reconcile or GC
    /// failures.
    pub fn finish(&self) -> Result<ExternalImportReport, FoldclipError> {
        let session = {
            let mut guard = self.lock_state();
            guard.take().ok_or_else(|| {
                FoldclipError::InvalidInput("external import session has already ended".to_owned())
            })?
        };

        let config = session.config().clone();
        let reconcile_report = {
            let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
            cache.reconcile(&self.folder, &config)?
        };
        self.watcher.note_reconcile_completed();

        let mut execution = session.into_execution();
        self.register_self_writes(&execution.written_relative_paths);
        emit_zone_changes(self.listener.as_ref(), &reconcile_report);

        let gc_report = run_gc_split(
            &self.cache,
            &self.folder,
            &config,
            current_utc_millis()?,
            Some(&self.watcher.self_write_guard()),
        )?;
        execution.report.history_clips_pruned_by_gc = gc_report.clips_removed;
        if gc_report.clips_removed > 0 {
            self.listener.on_event(CoreEvent::HistoryChanged {
                added: 0,
                updated: 0,
                removed: gc_report.clips_removed,
            });
        }

        Ok(execution.report)
    }

    /// Ends the session without running GC, running a synchronous best-effort `Reconcile` if any
    /// files were persisted. Idempotent.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::Io`] or [`FoldclipError::LocalCache`] if the reconcile fails.
    pub fn abort(&self) -> Result<(), FoldclipError> {
        let session = {
            let mut guard = self.lock_state();
            guard.take()
        };
        let Some(session) = session else {
            return Ok(());
        };
        if session.written_relative_paths().is_empty() {
            return Ok(());
        }
        let reconcile_report = {
            let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
            cache.reconcile(&self.folder, session.config())?
        };
        self.watcher.note_reconcile_completed();
        self.register_self_writes(session.written_relative_paths());
        emit_zone_changes(self.listener.as_ref(), &reconcile_report);
        Ok(())
    }
}

impl Drop for ManagedExternalImportSession {
    fn drop(&mut self) {
        let session = self
            .state
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(session) = session {
            if !session.written_relative_paths().is_empty() {
                self.watcher.request_reconcile();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::{Duration, Instant};

    use tempfile::TempDir;

    use super::FoldclipEngine;
    use crate::clip::SidecarOption;
    use crate::event::{CoreEvent, CoreEventListener};
    use crate::external_import::{
        ExternalImportClip, ExternalImportClipPayload, ExternalImportRequest,
    };
    use crate::model::ClipZone;

    #[derive(Default)]
    struct RecordingListener(Mutex<Vec<CoreEvent>>);

    impl CoreEventListener for RecordingListener {
        fn on_event(&self, event: CoreEvent) {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(event);
        }
    }

    #[test]
    fn dropping_unfinished_external_import_session_never_locks_cache_or_invokes_listener() {
        let sync_temp = TempDir::new().expect("sync temp");
        let cache_temp = TempDir::new().expect("cache temp");
        let listener = Arc::new(RecordingListener::default());
        let engine = FoldclipEngine::open(sync_temp.path(), cache_temp.path(), listener.clone())
            .expect("open engine");
        listener.0.lock().unwrap().clear();

        let session = engine
            .begin_external_import()
            .expect("begin external import");
        session
            .import_chunk(&ExternalImportRequest {
                clips: vec![ExternalImportClip {
                    zone: ClipZone::History,
                    payload: ExternalImportClipPayload::Text("dropped import".to_owned()),
                    created_at_ms: Some(1_700_000_000_000),
                    sidecar: SidecarOption::Disabled,
                }],
                snippet_groups: Vec::new(),
                clipy_snippets_xml: None,
            })
            .expect("import chunk");

        // Hold the cache mutex on the current thread while dropping `session`.
        // If Drop locked `cache` or ran synchronous reconcile, this would deadlock.
        let cache_guard = engine
            .cache()
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let started = Instant::now();
        drop(session);
        assert!(
            started.elapsed() < Duration::from_millis(50),
            "Drop must return immediately without blocking"
        );
        assert!(
            listener.0.lock().unwrap().is_empty(),
            "Drop must not invoke listener synchronously"
        );
        drop(cache_guard);

        for _ in 0..100 {
            if engine.stats().expect("stats").history_count == 1 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(engine.stats().expect("final stats").history_count, 1);
    }
}
