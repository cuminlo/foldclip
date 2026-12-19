//! [`CoreEngine`]: the long-lived UniFFI object owned by the native clients.
//!
//! All domain routing, `Local Cache` reconciliation, `SelfWriteGuard` registration, and event
//! dispatch live in [`foldclip_core::FoldclipEngine`]; this module only adapts arguments, return
//! types, and errors across the UniFFI boundary.

use std::path::PathBuf;
use std::sync::Arc;

use foldclip_core::{FoldclipEngine, SearchOptions};

use crate::error::CoreError;
use crate::external_import_session::ExternalImportSession;
use crate::listener::{CoreEventListener, ListenerBridge};
use crate::types::{
    widen, ClearHistoryReport, ClipSummary, ClipWriteOutcome, ConfigSnapshot,
    CreateSnippetGroupRequest, CreateSnippetRequest, ExternalImportReport, ExternalImportRequest,
    GcReport, HistoryOverview, MovedClip, PromoteClipOutcome, SearchResults, SearchScope, Snippet,
    SnippetGroup, SnippetGroupMove, SnippetMove, SnippetSummary, SyncConfig, SyncFolderStats,
    UpdateSnippetGroupRequest, UpdateSnippetRequest, WriteClipOptions,
};

/// Owns the `Sync Folder`, the `Local Cache` and the background file watcher for one client.
///
/// Create with [`CoreEngine::open`]; dropping the last handle or calling [`CoreEngine::close`]
/// stops the watcher thread. Clip, snippet and config methods reload `config.toml` first so edits
/// made outside the app apply without a restart; cache-only queries (`search`, `stats`,
/// `thumbnail_path`, `trim_memory`, snippet reads) use the last reconciled state.
#[derive(uniffi::Object)]
pub struct CoreEngine {
    inner: FoldclipEngine,
    cache_dir: PathBuf,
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
        let bridge = Arc::new(ListenerBridge::new(listener));
        let inner = FoldclipEngine::open(sync_folder, cache_dir, bridge)?;
        let cache_dir = inner.cache_dir_path().to_path_buf();
        Ok(Arc::new(Self { inner, cache_dir }))
    }

    /// Absolute path of the `Sync Folder` this engine manages.
    #[must_use]
    pub fn sync_folder_path(&self) -> String {
        self.inner.sync_folder_path().to_string_lossy().into_owned()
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
        Ok(HistoryOverview::from_core(
            self.inner.history_overview()?,
            &self.cache_dir,
        ))
    }

    /// Returns the clips of one fold group (see [`HistoryOverview::fold_groups`]).
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::InvalidConfig`] if `display.fold_group_size` is `0`, or a
    /// [`CoreError::LocalCache`] / config error if the cache or `config.toml` cannot be read.
    pub fn fold_group_clips(&self, group_index: u32) -> Result<Vec<ClipSummary>, CoreError> {
        Ok(self
            .inner
            .fold_group_clips(widen(group_index))?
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
        Ok(self
            .inner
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
        let results = self.inner.search(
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
        Ok(self.inner.load_clip_text(&relative_path)?)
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
        Ok(self.inner.load_clip_image(&relative_path)?)
    }

    /// Loads the ordered local file paths of a local-only `File Clip` on demand.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::InvalidPath`] if `relative_path` is not a local file clip key,
    /// [`CoreError::NotFound`] if the entry does not exist, or [`CoreError::LocalCache`] on
    /// SQLite errors.
    pub fn load_clip_file_paths(&self, relative_path: String) -> Result<Vec<String>, CoreError> {
        Ok(self.inner.load_clip_file_paths(&relative_path)?)
    }

    /// Returns the indexed counts and total payload bytes of the `Sync Folder`.
    ///
    /// # Errors
    ///
    /// Returns a [`CoreError::LocalCache`] if the cache cannot be queried.
    pub fn stats(&self) -> Result<SyncFolderStats, CoreError> {
        Ok(self.inner.stats()?.into())
    }

    /// Returns the absolute path of a cached thumbnail, or `None` when none has been generated.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::InvalidInput`] if `hash` is not a BLAKE3 hex digest.
    pub fn thumbnail_path(&self, hash: String) -> Result<Option<String>, CoreError> {
        Ok(self
            .inner
            .thumbnail_path(&hash)?
            .map(|path| path.to_string_lossy().into_owned()))
    }

    /// Reads `<Sync Folder>/config.toml` with per-field fallbacks and the warnings it produced.
    ///
    /// # Errors
    ///
    /// Returns a config error if `config.toml` cannot be read.
    pub fn config(&self) -> Result<ConfigSnapshot, CoreError> {
        let loaded = self.inner.config()?;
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
        let core_config: foldclip_core::SyncConfig = config.into();
        let loaded = self.inner.update_config(&core_config)?;
        Ok(ConfigSnapshot {
            config: loaded.config.into(),
            existed: loaded.existed,
            warnings: loaded.warnings.into_iter().map(Into::into).collect(),
        })
    }

    /// Stops the background file watcher thread and joins it. Idempotent: later calls are
    /// no-ops. The engine stays usable for queries and writes, but external file changes are no
    /// longer observed.
    pub fn close(&self) {
        self.inner.close();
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
        Ok(self.inner.reconcile()?)
    }

    /// Enqueues a non-blocking background `Reconcile` on the watcher's single-flight queue and
    /// returns immediately. Duplicate requests while a scan is queued or running are coalesced
    /// into at most one follow-up pass.
    pub fn request_reconcile(&self) {
        self.inner.request_reconcile();
    }

    /// Runs `History Clip` garbage collection now and emits `HistoryChanged` for removed clips.
    ///
    /// # Errors
    ///
    /// Returns a config, [`CoreError::Io`], or [`CoreError::LocalCache`] error.
    pub fn run_gc(&self) -> Result<GcReport, CoreError> {
        Ok(self.inner.run_gc()?.into())
    }

    /// Releases SQLite page cache and cached image buffers. Call when hidden for 15 s or on
    /// `onTrimMemory`; the next query re-reads what it needs.
    ///
    /// # Errors
    ///
    /// Returns a [`CoreError::LocalCache`] if SQLite rejects the shrink.
    pub fn trim_memory(&self) -> Result<(), CoreError> {
        Ok(self.inner.trim_memory()?)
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
        Ok(self.inner.write_text_clip(&text, &options.into())?.into())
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
        Ok(self.inner.write_image_clip(&bytes, &options.into())?.into())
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
        Ok(self.inner.write_file_clip(&paths, &options.into())?.into())
    }

    /// Moves a history clip into `pinned/`; emits `HistoryChanged` and `PinnedChanged`.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::InvalidInput`] for local-only `File Clip` entries, or
    /// [`CoreError::NotFound`] if `relative_path` is not an indexed history clip.
    pub fn pin_clip(&self, relative_path: String) -> Result<MovedClip, CoreError> {
        Ok(self.inner.pin_clip(&relative_path)?.into())
    }

    /// Moves a pinned clip back into `history/`; emits `HistoryChanged` and `PinnedChanged`.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::InvalidInput`] for local-only `File Clip` entries, or
    /// [`CoreError::NotFound`] if `relative_path` is not a pinned clip.
    pub fn unpin_clip(&self, relative_path: String) -> Result<MovedClip, CoreError> {
        Ok(self.inner.unpin_clip(&relative_path)?.into())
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
        Ok(self.inner.delete_clip(&relative_path)?)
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
        Ok(self.inner.clear_history()?.into())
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
        Ok(self.inner.promote_history_clip(&relative_path)?.into())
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
        Ok(self.inner.create_snippet_group(&request.into())?.into())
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
        Ok(self
            .inner
            .update_snippet_group(&group_id, &request.into())?
            .into())
    }

    /// Deletes a snippet group and all of its snippets.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::NotFound`] if `group_id` is unknown.
    pub fn delete_snippet_group(&self, group_id: String) -> Result<(), CoreError> {
        Ok(self.inner.delete_snippet_group(&group_id)?)
    }

    /// Creates a snippet from a title and body, then emits `SnippetsChanged`.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::NotFound`] for an unknown `group_id` and
    /// [`CoreError::AlreadyExists`] for a duplicate title.
    pub fn create_snippet(&self, request: CreateSnippetRequest) -> Result<Snippet, CoreError> {
        Ok(self.inner.create_snippet(&request.into())?.into())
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
        Ok(self
            .inner
            .update_snippet(&relative_path, &request.into())?
            .into())
    }

    /// Deletes a snippet.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::NotFound`] if `relative_path` is not a snippet.
    pub fn delete_snippet(&self, relative_path: String) -> Result<(), CoreError> {
        Ok(self.inner.delete_snippet(&relative_path)?)
    }

    /// Returns every snippet group, in display order.
    ///
    /// # Errors
    ///
    /// Returns an [`CoreError::Io`] or [`CoreError::Serialization`] error if a group's
    /// `meta.toml` cannot be read.
    pub fn list_snippet_groups(&self) -> Result<Vec<SnippetGroup>, CoreError> {
        Ok(self
            .inner
            .list_snippet_groups()?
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
        Ok(self
            .inner
            .list_snippets()?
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
            .inner
            .list_enabled_snippet_groups()?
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
            .inner
            .list_enabled_snippet_summaries()?
            .into_iter()
            .map(SnippetSummary::from)
            .collect())
    }

    /// Returns every snippet summary (enabled and disabled), without bodies, in display order.
    ///
    /// # Errors
    ///
    /// Returns a [`CoreError::LocalCache`] if the cache cannot be queried.
    pub fn list_snippet_summaries(&self) -> Result<Vec<SnippetSummary>, CoreError> {
        Ok(self
            .inner
            .list_snippet_summaries()?
            .into_iter()
            .map(SnippetSummary::from)
            .collect())
    }

    /// Moves a snippet within its group using core-owned ordering and validation.
    ///
    /// # Errors
    ///
    /// Returns a [`CoreError::NotFound`] or [`CoreError::InvalidInput`] for invalid requests,
    /// or a persistence/local-cache error if the update cannot be applied.
    pub fn move_snippet(&self, request: SnippetMove) -> Result<(), CoreError> {
        let request: foldclip_core::SnippetMove = request.into();
        Ok(self.inner.move_snippet(&request)?)
    }

    /// Moves a snippet group using core-owned ordering and validation.
    ///
    /// # Errors
    ///
    /// Returns a [`CoreError::NotFound`] or [`CoreError::InvalidInput`] for invalid requests,
    /// or a persistence/local-cache error if the update cannot be applied.
    pub fn move_snippet_group(&self, request: SnippetGroupMove) -> Result<(), CoreError> {
        let request: foldclip_core::SnippetGroupMove = request.into();
        Ok(self.inner.move_snippet_group(&request)?)
    }

    /// Returns one snippet with its body.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::NotFound`] if `relative_path` is not a snippet.
    pub fn read_snippet(&self, relative_path: String) -> Result<Snippet, CoreError> {
        Ok(self.inner.read_snippet(&relative_path)?.into())
    }

    /// Opens a stateful chunked **External Import** session that reuses deduplication indices
    /// across chunks and defers `LocalCache::reconcile` and `LocalCache::run_gc` until
    /// [`ExternalImportSession::finish`].
    ///
    /// # Errors
    ///
    /// Returns a config error if `config.toml` cannot be read.
    pub fn begin_external_import(&self) -> Result<Arc<ExternalImportSession>, CoreError> {
        Ok(Arc::new(ExternalImportSession::new(
            self.inner.begin_external_import()?,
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
        Ok(self.inner.import_external_batch(&request.into())?.into())
    }
}
