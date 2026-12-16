//! Stateful UniFFI session for chunked **External Import**.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use foldclip_core::{
    emit_zone_changes, CoreEvent as CoreDomainEvent, ExternalImportSession as CoreSession,
    FileWatcher, LocalCache, SyncFolder,
};

use crate::error::CoreError;
use crate::listener::ListenerBridge;
use crate::types::{ExternalImportReport, ExternalImportRequest};

/// Stateful **External Import** session opened via `CoreEngine::begin_external_import`.
///
/// Builds the BLAKE3 and `Snippet Group` deduplication indices once on demand, accepts multiple
/// [`Self::import_chunk`] submissions without scanning or reconciling `Local Cache` on each chunk,
/// and finishes with a single `LocalCache::reconcile`, a single `LocalCache::run_gc`, and one batch
/// of `CoreEvent` notifications in [`Self::finish`].
#[derive(uniffi::Object)]
pub struct ExternalImportSession {
    folder: SyncFolder,
    listener: ListenerBridge,
    cache: Arc<Mutex<LocalCache>>,
    watcher: Arc<FileWatcher>,
    state: Mutex<Option<CoreSession>>,
}

impl ExternalImportSession {
    pub(crate) fn new(
        folder: SyncFolder,
        listener: ListenerBridge,
        cache: Arc<Mutex<LocalCache>>,
        watcher: Arc<FileWatcher>,
        core_session: CoreSession,
    ) -> Self {
        Self {
            folder,
            listener,
            cache,
            watcher,
            state: Mutex::new(Some(core_session)),
        }
    }

    fn lock_state(&self) -> MutexGuard<'_, Option<CoreSession>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_cache(&self) -> MutexGuard<'_, LocalCache> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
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

    fn reconcile_session_writes(&self, session: &CoreSession) -> Result<(), CoreError> {
        if session.written_relative_paths().is_empty() {
            return Ok(());
        }
        let reconcile_report = {
            let mut cache = self.lock_cache();
            cache.reconcile(&self.folder, session.config())?
        };
        self.watcher.note_reconcile_completed();
        self.register_self_writes(session.written_relative_paths());
        emit_zone_changes(&self.listener, &reconcile_report);
        Ok(())
    }
}

#[uniffi::export]
impl ExternalImportSession {
    /// Validates, deduplicates, and writes one chunk of clips, snippet groups, or Clipy XML into
    /// the `Sync Folder` without reconciling `Local Cache` or running GC yet.
    ///
    /// Any files successfully persisted during this chunk are immediately registered with the
    /// watcher's `SelfWriteGuard` and stay on disk even if a later item or chunk fails.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::InvalidInput`] if the session has already ended or `clipy_snippets_xml`
    /// is malformed, or [`CoreError::Io`] / [`CoreError::WriteVerificationFailed`] /
    /// [`CoreError::Serialization`] on persistence failures.
    pub fn import_chunk(&self, request: ExternalImportRequest) -> Result<(), CoreError> {
        let mut guard = self.lock_state();
        let Some(session) = guard.as_mut() else {
            return Err(CoreError::InvalidInput {
                message: "external import session has already ended".to_owned(),
            });
        };

        let written_before = session.written_relative_paths().len();
        let result = session.import_chunk(&request.into());
        let written_after = session.written_relative_paths();
        if written_after.len() > written_before {
            self.register_self_writes(&written_after[written_before..]);
        }
        Ok(result?)
    }

    /// Completes the session with a single `LocalCache::reconcile`, a single `LocalCache::run_gc`,
    /// `SelfWriteGuard` registration, and `CoreEvent` notifications, returning the merged
    /// [`ExternalImportReport`].
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::InvalidInput`] if the session has already ended, or a
    /// [`CoreError::Io`] / [`CoreError::LocalCache`] error if reconciliation or GC fails.
    pub fn finish(&self) -> Result<ExternalImportReport, CoreError> {
        let session = {
            let mut guard = self.lock_state();
            guard.take().ok_or_else(|| CoreError::InvalidInput {
                message: "external import session has already ended".to_owned(),
            })?
        };

        let (reconcile_report, gc_report) = {
            let mut cache = self.lock_cache();
            let reconcile_report = cache.reconcile(&self.folder, session.config())?;
            let gc_report = cache.run_gc(&self.folder, session.config())?;
            (reconcile_report, gc_report)
        };
        self.watcher.note_reconcile_completed();

        let mut execution = session.into_execution();
        execution.report.history_clips_pruned_by_gc = gc_report.clips_removed;
        self.register_self_writes(&execution.written_relative_paths);

        emit_zone_changes(&self.listener, &reconcile_report);
        if gc_report.clips_removed > 0 {
            foldclip_core::CoreEventListener::on_event(
                &self.listener,
                CoreDomainEvent::HistoryChanged {
                    added: 0,
                    updated: 0,
                    removed: gc_report.clips_removed,
                },
            );
        }

        Ok(execution.report.into())
    }

    /// Ends the session without running GC or rolling back any files already written to the
    /// `Sync Folder`, running a best-effort `Reconcile` if any files were persisted so `Local Cache`
    /// stays consistent with disk. Idempotent.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::Io`] or [`CoreError::LocalCache`] if the best-effort `Reconcile` fails.
    pub fn abort(&self) -> Result<(), CoreError> {
        let session = {
            let mut guard = self.lock_state();
            guard.take()
        };
        let Some(session) = session else {
            return Ok(());
        };
        self.reconcile_session_writes(&session)
    }
}

impl Drop for ExternalImportSession {
    fn drop(&mut self) {
        let session = self
            .state
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(session) = session {
            let _ = self.reconcile_session_writes(&session);
        }
    }
}
