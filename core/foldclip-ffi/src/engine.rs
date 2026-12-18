//! [`CoreEngine`]: the long-lived UniFFI object owned by the native clients.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use foldclip_core::{
    create_snippet, create_snippet_group, delete_clip, delete_snippet, delete_snippet_group,
    emit_config_warnings, emit_zone_changes, is_local_file_clip_path, list_snippet_groups,
    list_snippets, load_clip_image, load_clip_text, pin_clip, promote_history_clip, read_snippet,
    unpin_clip, update_snippet, update_snippet_group, write_image_history_clip,
    write_text_history_clip, CoreEvent as CoreCoreEvent, CoreEventListener as _,
    ExternalImportSession as CoreExternalImportSession, FileWatcher, LocalCache,
    PromoteClipOutcome as CorePromoteClipOutcome, ReconcileReport, SearchOptions,
    SyncConfig as CoreSyncConfig, SyncFolder,
};

use crate::error::CoreError;
use crate::external_import_session::ExternalImportSession;
use crate::listener::{CoreEventListener, ListenerBridge};
use crate::types::{
    widen, ClearHistoryReport, ClipSummary, ClipWriteOutcome, ConfigSnapshot,
    CreateSnippetGroupRequest, CreateSnippetRequest, ExternalImportReport, ExternalImportRequest,
    GcReport, HistoryOverview, MovedClip, PromoteClipOutcome, SearchResults, SearchScope, Snippet,
    SnippetGroup, SnippetSummary, SyncConfig, SyncFolderStats, UpdateSnippetGroupRequest,
    UpdateSnippetRequest, WriteClipOptions,
};

/// Owns the `Sync Folder`, the `Local Cache` and the background file watcher for one client.
///
/// Create with [`CoreEngine::open`]; dropping the last handle or calling [`CoreEngine::close`]
/// stops the watcher thread. Clip, snippet and config methods reload `config.toml` first so edits
/// made outside the app apply without a restart; cache-only queries (`search`, `stats`,
/// `thumbnail_path`, `trim_memory`, snippet reads) use the last reconciled state.
#[derive(uniffi::Object)]
pub struct CoreEngine {
    folder: SyncFolder,
    cache_dir: PathBuf,
    listener: ListenerBridge,
    /// The watcher's `Local Cache`, locked only for the duration of each query.
    cache: Arc<Mutex<LocalCache>>,
    watcher: Arc<FileWatcher>,
}

fn absolute_open_path(label: &str, path: &str) -> Result<PathBuf, CoreError> {
    if path.is_empty() {
        return Err(CoreError::InvalidPath {
            message: format!("{label} path cannot be empty"),
        });
    }
    std::path::absolute(path).map_err(|err| CoreError::InvalidPath {
        message: format!("{label} path is invalid: {err}"),
    })
}

#[uniffi::export]
impl CoreEngine {
    /// Opens (creating if needed) the `Sync Folder`, opens the `Local Cache` under `cache_dir`
    /// (which must live outside the `Sync Folder`), runs an initial `Reconcile` and starts
    /// watching. Initial events and `config.toml` warnings reach `listener` before this returns.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::InvalidPath`] if `cache_dir` is empty or inside the `Sync Folder`,
    /// [`CoreError::Io`] if either directory cannot be created, and [`CoreError::LocalCache`] if
    /// `index.db` cannot be opened.
    #[uniffi::constructor]
    pub fn open(
        sync_folder: String,
        cache_dir: String,
        listener: Arc<dyn CoreEventListener>,
    ) -> Result<Arc<Self>, CoreError> {
        let sync_folder = absolute_open_path("sync folder", &sync_folder)?;
        let cache_dir = absolute_open_path("local cache directory", &cache_dir)?;
        let folder = SyncFolder::init(&sync_folder)?;
        let cache = LocalCache::open(&folder, &cache_dir)?;
        let listener = ListenerBridge::new(listener);
        let watcher = Arc::new(FileWatcher::start(
            folder.clone(),
            cache,
            Arc::new(listener.clone()),
        )?);
        let cache = watcher.cache();
        Ok(Arc::new(Self {
            folder,
            cache_dir,
            listener,
            cache,
            watcher,
        }))
    }

    /// Absolute path of the `Sync Folder` this engine manages.
    #[must_use]
    pub fn sync_folder_path(&self) -> String {
        self.folder.root().to_string_lossy().into_owned()
    }

    /// Absolute path of the `Local Cache` directory (`index.db`, thumbnails).
    #[must_use]
    pub fn cache_dir_path(&self) -> String {
        self.cache_dir.to_string_lossy().into_owned()
    }

    /// Returns pinned clips, the visible history window and the remaining fold groups.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::InvalidConfig`] if `display.fold_group_size` is `0`, or a
    /// [`CoreError::LocalCache`] / config error if the cache or `config.toml` cannot be read.
    pub fn history_overview(&self) -> Result<HistoryOverview, CoreError> {
        let config = self.load_config()?;
        let cache = self.lock_cache();
        let overview = cache.query_history_overview(&config.display)?;
        Ok(HistoryOverview::from_core(overview, &self.cache_dir))
    }

    /// Returns the clips of one fold group (see [`HistoryOverview::fold_groups`]).
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::InvalidConfig`] if `display.fold_group_size` is `0`, or a
    /// [`CoreError::LocalCache`] / config error if the cache or `config.toml` cannot be read.
    pub fn fold_group_clips(&self, group_index: u32) -> Result<Vec<ClipSummary>, CoreError> {
        let config = self.load_config()?;
        let cache = self.lock_cache();
        Ok(cache
            .query_fold_group_clips(&config.display, widen(group_index))?
            .into_iter()
            .map(|summary| ClipSummary::from_core(summary, &self.cache_dir))
            .collect())
    }

    /// Returns every `History Clip` summary (text, image and local `File Clip`), newest first
    /// (`created_at_ms DESC`, `relative_path ASC`), without pagination or `Fold Group`
    /// aggregation. `Pinned Clip` and `Snippet` entries are excluded.
    ///
    /// # Errors
    ///
    /// Returns a [`CoreError::LocalCache`] if the cache cannot be queried.
    pub fn all_history_clips(&self) -> Result<Vec<ClipSummary>, CoreError> {
        let cache = self.lock_cache();
        Ok(cache
            .all_history_clips()?
            .into_iter()
            .map(|summary| ClipSummary::from_core(summary, &self.cache_dir))
            .collect())
    }

    /// Full-text search across clips and/or snippets, at most `limit` rows per section.
    ///
    /// # Errors
    ///
    /// Returns a [`CoreError::LocalCache`] if the search index cannot be queried.
    pub fn search(
        &self,
        query: String,
        scope: SearchScope,
        limit: u32,
    ) -> Result<SearchResults, CoreError> {
        let cache = self.lock_cache();
        let results = cache.search(
            &query,
            SearchOptions {
                scope: scope.into(),
                limit: widen(limit),
            },
        )?;
        Ok(SearchResults::from_core(results, &self.cache_dir))
    }

    /// Loads the full UTF-8 text of a clip (`preview_text` is only a prefix).
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::NotFound`] if the file no longer exists and
    /// [`CoreError::InvalidUtf8`] if it is not text.
    pub fn load_clip_text(&self, relative_path: String) -> Result<String, CoreError> {
        let config = self.load_config()?;
        Ok(load_clip_text(&self.folder, &config, &relative_path)?)
    }

    /// Loads the full original image bytes (PNG / JPEG / WebP / GIF) of a clip for preview.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::InvalidPath`] if `relative_path` is not a valid image path,
    /// [`CoreError::NotFound`] if the file no longer exists, [`CoreError::PayloadTooLarge`]
    /// beyond `history.max_image_size_mb`, or [`CoreError::InvalidImage`] if the bytes fail
    /// image header validation.
    pub fn load_clip_image(&self, relative_path: String) -> Result<Vec<u8>, CoreError> {
        let config = self.load_config()?;
        Ok(load_clip_image(&self.folder, &config, &relative_path)?)
    }

    /// Loads the ordered local file paths of a local-only `File Clip` on demand.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::InvalidPath`] if `relative_path` is not a local file clip key,
    /// [`CoreError::NotFound`] if the entry does not exist, or [`CoreError::LocalCache`] on
    /// SQLite errors.
    pub fn load_clip_file_paths(&self, relative_path: String) -> Result<Vec<String>, CoreError> {
        Ok(self.lock_cache().load_file_clip_paths(&relative_path)?)
    }

    /// Returns the indexed counts and total payload bytes of the `Sync Folder`.
    ///
    /// # Errors
    ///
    /// Returns a [`CoreError::LocalCache`] if the cache cannot be queried.
    pub fn stats(&self) -> Result<SyncFolderStats, CoreError> {
        Ok(self.lock_cache().stats()?.into())
    }

    /// Returns the absolute path of a cached thumbnail, or `None` when none has been generated.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::InvalidInput`] if `hash` is not a BLAKE3 hex digest.
    pub fn thumbnail_path(&self, hash: String) -> Result<Option<String>, CoreError> {
        let path = self.lock_cache().thumbnail_path(&hash)?;
        Ok(path.exists().then(|| path.to_string_lossy().into_owned()))
    }

    /// Reads `<Sync Folder>/config.toml` with per-field fallbacks and the warnings it produced.
    ///
    /// # Errors
    ///
    /// Returns a config error if `config.toml` cannot be read.
    pub fn config(&self) -> Result<ConfigSnapshot, CoreError> {
        let loaded = CoreSyncConfig::load_from_folder(self.folder.root())?;
        Ok(ConfigSnapshot {
            config: loaded.config.into(),
            existed: loaded.existed,
            warnings: loaded.warnings.into_iter().map(Into::into).collect(),
        })
    }

    /// Validates and writes the whole `config.toml`, then returns the reloaded snapshot.
    ///
    /// `config.toml` is deliberately not registered as a self-write: the watcher notices the
    /// external-style change and reloads its effective configuration.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::InvalidConfig`] when `schema`, `history.max_image_size_mb`,
    /// `history.max_text_size_mb`, `display.default_visible_history` or `display.fold_group_size`
    /// is zero (`history.max_items` and `history.max_age_days` use `0` for unlimited), or
    /// [`CoreError::Serialization`] / [`CoreError::Io`] if the file cannot be written.
    pub fn update_config(&self, config: SyncConfig) -> Result<ConfigSnapshot, CoreError> {
        let core_config: CoreSyncConfig = config.into();
        core_config.save_to_folder(self.folder.root())?;
        self.config()
    }

    /// Stops the background file watcher thread and joins it. Idempotent: later calls are
    /// no-ops. The engine stays usable for queries and writes, but external file changes are no
    /// longer observed.
    pub fn close(&self) {
        self.watcher.stop();
    }

    /// Re-scans the `Sync Folder` into the `Local Cache`, emits any `config.toml` warnings and
    /// the resulting zone changes. Use after the app returns from the background or a sync tool
    /// finishes. Snippet conflict copies reach the listener as `ConflictDetected` from the file
    /// watcher only, so repeated calls do not re-announce old conflicts.
    ///
    /// # Errors
    ///
    /// Returns a config, [`CoreError::Io`], or [`CoreError::LocalCache`] error.
    pub fn reconcile(&self) -> Result<(), CoreError> {
        let loaded = CoreSyncConfig::load_from_folder(self.folder.root())?;
        emit_config_warnings(&self.listener, &loaded.warnings);
        let report = self.reconcile_cache(&loaded.config)?;
        emit_zone_changes(&self.listener, &report);
        Ok(())
    }

    /// Enqueues a non-blocking background `Reconcile` on the watcher's single-flight queue and
    /// returns immediately. Duplicate requests while a scan is queued or running are coalesced
    /// into at most one follow-up pass.
    pub fn request_reconcile(&self) {
        self.watcher.request_reconcile();
    }

    /// Runs `History Clip` garbage collection now and emits `HistoryChanged` for removed clips.
    ///
    /// # Errors
    ///
    /// Returns a config, [`CoreError::Io`], or [`CoreError::LocalCache`] error.
    pub fn run_gc(&self) -> Result<GcReport, CoreError> {
        Ok(self.watcher.run_gc()?.into())
    }

    /// Releases SQLite page cache and cached image buffers. Call when hidden for 15 s or on
    /// `onTrimMemory`; the next query re-reads what it needs.
    ///
    /// # Errors
    ///
    /// Returns a [`CoreError::LocalCache`] if SQLite rejects the shrink.
    pub fn trim_memory(&self) -> Result<(), CoreError> {
        Ok(self.lock_cache().trim_memory()?)
    }

    /// Writes a text clip (deduplicated against history and pinned clips), then re-indexes and
    /// emits `HistoryChanged`.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::PayloadTooLarge`] beyond `history.max_text_size_mb` and
    /// [`CoreError::InvalidTimestamp`] for an out-of-range `created_at_ms`.
    pub fn write_text_clip(
        &self,
        text: String,
        options: WriteClipOptions,
    ) -> Result<ClipWriteOutcome, CoreError> {
        let config = self.load_config()?;
        let outcome = write_text_history_clip(&self.folder, &config, &text, &options.into())?;
        self.finish_write(&config, &outcome)?;
        Ok(outcome.into())
    }

    /// Writes an image clip (PNG / JPEG / WebP / GIF), then re-indexes and emits
    /// `HistoryChanged`.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::InvalidImage`] for undecodable bytes and
    /// [`CoreError::PayloadTooLarge`] beyond `history.max_image_size_mb`.
    pub fn write_image_clip(
        &self,
        bytes: Vec<u8>,
        options: WriteClipOptions,
    ) -> Result<ClipWriteOutcome, CoreError> {
        let config = self.load_config()?;
        let outcome = write_image_history_clip(&self.folder, &config, &bytes, &options.into())?;
        self.finish_write(&config, &outcome)?;
        Ok(outcome.into())
    }

    /// Writes a local-only `File Clip` referencing an ordered list of local paths into
    /// `Local Cache`, deduplicating identical ordered path lists and emitting `HistoryChanged`.
    /// Never writes to `Sync Folder`.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::InvalidInput`] if `paths` is empty or contains invalid items,
    /// [`CoreError::InvalidTimestamp`] for an out-of-range `created_at_ms`, or
    /// [`CoreError::LocalCache`] on SQLite failures.
    pub fn write_file_clip(
        &self,
        paths: Vec<String>,
        options: WriteClipOptions,
    ) -> Result<ClipWriteOutcome, CoreError> {
        let written = self.lock_cache().write_file_clip(&paths, &options.into())?;
        let event = if written.replaced_paths.is_empty() {
            CoreCoreEvent::HistoryChanged {
                added: 1,
                updated: 0,
                removed: 0,
            }
        } else {
            CoreCoreEvent::HistoryChanged {
                added: 0,
                updated: 1,
                removed: 0,
            }
        };
        self.listener.on_event(event);
        Ok(ClipWriteOutcome::Written(written.into()))
    }

    /// Moves a history clip into `pinned/`; emits `HistoryChanged` and `PinnedChanged`.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::InvalidInput`] for local-only `File Clip` entries, or
    /// [`CoreError::NotFound`] if `relative_path` is not an indexed history clip.
    pub fn pin_clip(&self, relative_path: String) -> Result<MovedClip, CoreError> {
        if is_local_file_clip_path(&relative_path) {
            return Err(CoreError::InvalidInput {
                message: "local-only file clips cannot be pinned".to_owned(),
            });
        }
        let config = self.load_config()?;
        let moved = pin_clip(&self.folder, &config, Path::new(&relative_path))?;
        self.finish_moved_clip(&config, &moved)?;
        Ok(moved.into())
    }

    /// Moves a pinned clip back into `history/`; emits `HistoryChanged` and `PinnedChanged`.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::InvalidInput`] for local-only `File Clip` entries, or
    /// [`CoreError::NotFound`] if `relative_path` is not a pinned clip.
    pub fn unpin_clip(&self, relative_path: String) -> Result<MovedClip, CoreError> {
        if is_local_file_clip_path(&relative_path) {
            return Err(CoreError::InvalidInput {
                message: "local-only file clips cannot be unpinned".to_owned(),
            });
        }
        let config = self.load_config()?;
        let moved = unpin_clip(&self.folder, &config, Path::new(&relative_path))?;
        self.finish_moved_clip(&config, &moved)?;
        Ok(moved.into())
    }

    /// Deletes a clip and its optional `Sidecar`, then re-indexes and emits `HistoryChanged` /
    /// `PinnedChanged`. Any cached thumbnail for the clip is pruned during the reconcile.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::InvalidPath`] if `relative_path` is not a supported clip under
    /// `history/` or `pinned/` (or a local `File Clip` key), [`CoreError::NotFound`] if the
    /// clip does not exist, or a [`CoreError::Io`] / config error if removal or re-indexing fails.
    pub fn delete_clip(&self, relative_path: String) -> Result<(), CoreError> {
        if is_local_file_clip_path(&relative_path) {
            self.lock_cache().delete_local_file_clip(&relative_path)?;
            self.listener.on_event(CoreCoreEvent::HistoryChanged {
                added: 0,
                updated: 0,
                removed: 1,
            });
            return Ok(());
        }
        let config = self.load_config()?;
        delete_clip(&self.folder, Path::new(&relative_path))?;
        self.emit_reconcile(&config)
    }

    /// Removes all `History Clip` files, paired/orphaned `Sidecar` files, and empty date
    /// directories under `history/`, clears `history` rows from `Local Cache` (preserving
    /// `pinned/`, `snippets/`, `config.toml`, `.gitignore`, and `.stignore`), and emits
    /// `HistoryChanged` when any history clip was removed.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::Io`] on filesystem removal failures or [`CoreError::LocalCache`] on
    /// SQLite cache failures.
    pub fn clear_history(&self) -> Result<ClearHistoryReport, CoreError> {
        Ok(self.watcher.clear_history()?.into())
    }

    /// Promotes a standard `History Clip` to the current UTC timestamp path
    /// `history/<today>/<now>_<hash8>.<ext>`, updating its `Sidecar` `created_at_ms` when present,
    /// re-indexing `Local Cache`, and emitting `HistoryChanged`.
    ///
    /// For local-only `File Clip` entries, refreshes `created_at_ms` inside `Local Cache` and emits
    /// `HistoryChanged`. `Pinned Clip` entries and manually placed non-standard files are left
    /// untouched and return [`PromoteClipOutcome::Skipped`] without error.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::InvalidPath`] if `relative_path` escapes `history/` or `pinned/`,
    /// [`CoreError::NotFound`] if the clip does not exist, [`CoreError::AlreadyExists`] if the
    /// destination path already exists, or [`CoreError::Io`] / [`CoreError::LocalCache`] on disk
    /// or cache failures.
    pub fn promote_history_clip(
        &self,
        relative_path: String,
    ) -> Result<PromoteClipOutcome, CoreError> {
        if is_local_file_clip_path(&relative_path) {
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|_| CoreError::InvalidTimestamp { value_ms: -1 })
                .and_then(|d| {
                    i64::try_from(d.as_millis())
                        .map_err(|_| CoreError::InvalidTimestamp { value_ms: i64::MAX })
                })?;
            let outcome = self
                .lock_cache()
                .promote_local_file_clip(&relative_path, now_ms)?;
            if matches!(outcome, CorePromoteClipOutcome::Promoted(_)) {
                self.listener.on_event(CoreCoreEvent::HistoryChanged {
                    added: 0,
                    updated: 1,
                    removed: 0,
                });
            }
            return Ok(outcome.into());
        }
        let config = self.load_config()?;
        let outcome = promote_history_clip(&self.folder, &config, Path::new(&relative_path))?;
        if let CorePromoteClipOutcome::Promoted(ref moved) = outcome {
            self.finish_moved_clip(&config, moved)?;
        }
        Ok(outcome.into())
    }

    /// Creates `snippets/<dir_name>/` and emits `SnippetsChanged`.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::AlreadyExists`] for a duplicate name or id.
    pub fn create_snippet_group(
        &self,
        request: CreateSnippetGroupRequest,
    ) -> Result<SnippetGroup, CoreError> {
        let group = create_snippet_group(&self.folder, &request.into())?;
        self.finish_snippet_write(&[])?;
        Ok(group.into())
    }

    /// Renames, reorders, enables or disables a snippet group.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::NotFound`] if `group_id` is unknown.
    pub fn update_snippet_group(
        &self,
        group_id: String,
        request: UpdateSnippetGroupRequest,
    ) -> Result<SnippetGroup, CoreError> {
        let group = update_snippet_group(&self.folder, &group_id, &request.into())?;
        self.finish_snippet_write(&[])?;
        Ok(group.into())
    }

    /// Deletes a snippet group and all of its snippets.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::NotFound`] if `group_id` is unknown.
    pub fn delete_snippet_group(&self, group_id: String) -> Result<(), CoreError> {
        delete_snippet_group(&self.folder, &group_id)?;
        self.finish_snippet_write(&[])
    }

    /// Creates a snippet from a title and body, then emits `SnippetsChanged`.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::NotFound`] for an unknown `group_id` and
    /// [`CoreError::AlreadyExists`] for a duplicate title.
    pub fn create_snippet(&self, request: CreateSnippetRequest) -> Result<Snippet, CoreError> {
        let snippet = create_snippet(&self.folder, &request.into())?;
        self.finish_snippet_write(&[&snippet.summary.relative_path])?;
        Ok(snippet.into())
    }

    /// Updates a snippet's title, body, order or enabled flag. A title change renames the file
    /// to follow it; the returned snippet carries the final path.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::NotFound`] if `relative_path` is not a snippet.
    pub fn update_snippet(
        &self,
        relative_path: String,
        request: UpdateSnippetRequest,
    ) -> Result<Snippet, CoreError> {
        let snippet = update_snippet(&self.folder, &relative_path, &request.into())?;
        self.finish_snippet_write(&[&snippet.summary.relative_path])?;
        Ok(snippet.into())
    }

    /// Deletes a snippet.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::NotFound`] if `relative_path` is not a snippet.
    pub fn delete_snippet(&self, relative_path: String) -> Result<(), CoreError> {
        delete_snippet(&self.folder, &relative_path)?;
        self.finish_snippet_write(&[])
    }

    /// Returns every snippet group, in display order.
    ///
    /// # Errors
    ///
    /// Returns an [`CoreError::Io`] or [`CoreError::Serialization`] error if a group's
    /// `meta.toml` cannot be read.
    pub fn list_snippet_groups(&self) -> Result<Vec<SnippetGroup>, CoreError> {
        Ok(list_snippet_groups(&self.folder)?
            .into_iter()
            .map(SnippetGroup::from)
            .collect())
    }

    /// Returns every snippet with its body, in display order.
    ///
    /// # Errors
    ///
    /// Returns an [`CoreError::Io`] or [`CoreError::Serialization`] error if a snippet cannot be
    /// read.
    pub fn list_snippets(&self) -> Result<Vec<Snippet>, CoreError> {
        Ok(list_snippets(&self.folder)?
            .into_iter()
            .map(Snippet::from)
            .collect())
    }

    /// Returns enabled snippet groups with counts reflecting only enabled snippets, in display order.
    ///
    /// # Errors
    ///
    /// Returns a [`CoreError::LocalCache`] if the cache cannot be queried.
    pub fn list_enabled_snippet_groups(&self) -> Result<Vec<SnippetGroup>, CoreError> {
        Ok(self
            .lock_cache()
            .query_enabled_snippet_groups()?
            .into_iter()
            .map(SnippetGroup::from)
            .collect())
    }

    /// Returns enabled snippet summaries belonging to enabled groups, in display order.
    ///
    /// # Errors
    ///
    /// Returns a [`CoreError::LocalCache`] if the cache cannot be queried.
    pub fn list_enabled_snippet_summaries(&self) -> Result<Vec<SnippetSummary>, CoreError> {
        Ok(self
            .lock_cache()
            .query_enabled_snippet_summaries()?
            .into_iter()
            .map(SnippetSummary::from)
            .collect())
    }

    /// Returns one snippet with its body.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::NotFound`] if `relative_path` is not a snippet.
    pub fn read_snippet(&self, relative_path: String) -> Result<Snippet, CoreError> {
        Ok(read_snippet(&self.folder, &relative_path)?.into())
    }

    /// Opens a stateful chunked **External Import** session that reuses deduplication indices
    /// across chunks and defers `LocalCache::reconcile` and `LocalCache::run_gc` until
    /// [`ExternalImportSession::finish`].
    ///
    /// # Errors
    ///
    /// Returns a config error if `config.toml` cannot be read.
    pub fn begin_external_import(&self) -> Result<Arc<ExternalImportSession>, CoreError> {
        let config = self.load_config()?;
        let core_session = CoreExternalImportSession::new(self.folder.clone(), config);
        Ok(Arc::new(ExternalImportSession::new(
            self.folder.clone(),
            self.listener.clone(),
            Arc::clone(&self.cache),
            Arc::clone(&self.watcher),
            core_session,
        )))
    }

    /// Imports an external batch of clips, snippet groups, and optional Clipy `snippets.xml`
    /// content, then runs a single `Reconcile` and retention GC pass.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::InvalidInput`] if `request.clipy_snippets_xml` is malformed, or a
    /// [`CoreError::Io`], [`CoreError::WriteVerificationFailed`], [`CoreError::Serialization`],
    /// or [`CoreError::LocalCache`] error if persistence, reconciliation, or GC fails.
    pub fn import_external_batch(
        &self,
        request: ExternalImportRequest,
    ) -> Result<ExternalImportReport, CoreError> {
        let session = self.begin_external_import()?;
        if let Err(err) = session.import_chunk(request) {
            let _ = session.abort();
            return Err(err);
        }
        session.finish()
    }
}

impl CoreEngine {
    fn load_config(&self) -> Result<CoreSyncConfig, CoreError> {
        Ok(CoreSyncConfig::load_from_folder(self.folder.root())?.config)
    }

    fn lock_cache(&self) -> MutexGuard<'_, LocalCache> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn reconcile_cache(&self, config: &CoreSyncConfig) -> Result<ReconcileReport, CoreError> {
        let report = self.lock_cache().reconcile(&self.folder, config)?;
        self.watcher.note_reconcile_completed();
        Ok(report)
    }

    /// Records the engine's own writes so the watcher skips them, re-indexes the folder once and
    /// emits the zone changes synchronously.
    fn finish_write(
        &self,
        config: &CoreSyncConfig,
        outcome: &foldclip_core::ClipWriteOutcome,
    ) -> Result<(), CoreError> {
        if let foldclip_core::ClipWriteOutcome::Written(written) = outcome {
            self.watcher.record_self_write(&written.relative_path)?;
            if let Some(sidecar) = &written.sidecar_relative_path {
                self.watcher.record_self_write(sidecar)?;
            }
        }
        self.emit_reconcile(config)
    }

    fn finish_moved_clip(
        &self,
        config: &CoreSyncConfig,
        moved: &foldclip_core::MovedClip,
    ) -> Result<(), CoreError> {
        self.watcher.record_self_deletion(&moved.from_relative_path);
        if let Some(sidecar) = &moved.from_sidecar_relative_path {
            self.watcher.record_self_deletion(sidecar);
        }
        self.watcher.record_self_write(&moved.to_relative_path)?;
        if let Some(sidecar) = &moved.to_sidecar_relative_path {
            self.watcher.record_self_write(sidecar)?;
        }
        self.emit_reconcile(config)
    }

    /// Records the engine's own snippet writes, re-indexes the folder once and emits the zone
    /// changes synchronously. Only existing files can be hashed: deletions and group directory
    /// renames are left to the watcher's debounced reconcile, which emits no duplicate events.
    fn finish_snippet_write(&self, written_relative_paths: &[&str]) -> Result<(), CoreError> {
        for relative_path in written_relative_paths {
            self.watcher.record_self_write(relative_path)?;
        }
        let config = self.load_config()?;
        self.emit_reconcile(&config)
    }

    fn emit_reconcile(&self, config: &CoreSyncConfig) -> Result<(), CoreError> {
        let report = self.reconcile_cache(config)?;
        emit_zone_changes(&self.listener, &report);
        Ok(())
    }
}
