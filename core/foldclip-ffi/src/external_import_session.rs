//! Stateful UniFFI wrapper for [`ManagedExternalImportSession`].

use foldclip_core::ManagedExternalImportSession;

use crate::error::CoreError;
use crate::types::{ExternalImportReport, ExternalImportRequest};

/// Stateful **External Import** session opened via `CoreEngine::begin_external_import`.
///
/// Builds the BLAKE3 and `Snippet Group` deduplication indices once on demand, accepts multiple
/// [`Self::import_chunk`] submissions without scanning or reconciling `Local Cache` on each chunk,
/// and finishes with a single `LocalCache::reconcile`, zone-change dispatch, and split-lock GC in
/// [`Self::finish`]. Dropping an unfinished session never blocks on cache locks or listener
/// callbacks; it requests a non-blocking background `Reconcile` if any files were written.
#[derive(uniffi::Object)]
pub struct ExternalImportSession {
    inner: ManagedExternalImportSession,
}

impl ExternalImportSession {
    pub(crate) fn new(inner: ManagedExternalImportSession) -> Self {
        Self { inner }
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
        Ok(self.inner.import_chunk(&request.into())?)
    }

    /// Completes the session with a single `LocalCache::reconcile` (emitting zone events right
    /// after releasing the cache lock), `SelfWriteGuard` registration, and split-lock GC,
    /// returning the merged [`ExternalImportReport`].
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::InvalidInput`] if the session has already ended, or a
    /// [`CoreError::Io`] / [`CoreError::LocalCache`] / [`CoreError::InvalidConfig`] error if
    /// reconciliation or GC fails.
    pub fn finish(&self) -> Result<ExternalImportReport, CoreError> {
        Ok(self.inner.finish()?.into())
    }

    /// Ends the session without running GC or rolling back any files already written to the
    /// `Sync Folder`, running a best-effort `Reconcile` if any files were persisted so `Local Cache`
    /// stays consistent with disk. Idempotent.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::Io`] or [`CoreError::LocalCache`] if the best-effort `Reconcile` fails.
    pub fn abort(&self) -> Result<(), CoreError> {
        Ok(self.inner.abort()?)
    }
}
