use std::collections::HashMap;

use super::clips::{self, ZoneHashIndex};
use super::snippets::{self, GroupImportState};
use super::{
    parse_clipy_snippets_xml, ExternalImportExecution, ExternalImportReport, ExternalImportRequest,
};
use crate::config::SyncConfig;
use crate::error::FoldclipError;
use crate::sync_folder::SyncFolder;

/// Stateful **External Import** session that reuses deduplication indices across chunked writes.
///
/// The session lazily builds the `Sync Folder` BLAKE3 clip index and `Snippet Group` index on the
/// first chunk that contains clips or snippets, updates both in memory as chunks succeed, and
/// accumulates summary counts plus written `Sync Folder`-relative paths into a single
/// [`ExternalImportExecution`].
pub struct ExternalImportSession {
    folder: SyncFolder,
    config: SyncConfig,
    clip_index: Option<ZoneHashIndex>,
    snippet_index: Option<HashMap<String, GroupImportState>>,
    execution: ExternalImportExecution,
}

impl ExternalImportSession {
    /// Creates a new [`ExternalImportSession`] targeting `folder` with `config`.
    #[must_use]
    pub fn new(folder: SyncFolder, config: SyncConfig) -> Self {
        Self {
            folder,
            config,
            clip_index: None,
            snippet_index: None,
            execution: ExternalImportExecution::new(),
        }
    }

    /// Returns the [`SyncConfig`] captured when this session was created.
    #[must_use]
    pub fn config(&self) -> &SyncConfig {
        &self.config
    }

    /// Returns the cumulative import counters accumulated so far.
    #[must_use]
    pub fn report(&self) -> ExternalImportReport {
        self.execution.report
    }

    /// Returns all `Sync Folder`-relative POSIX paths written so far in this session.
    #[must_use]
    pub fn written_relative_paths(&self) -> &[String] {
        &self.execution.written_relative_paths
    }

    /// Validates and persists one chunk of clips, snippet groups, and optional Clipy `snippets.xml`
    /// content.
    ///
    /// Parses `request.clipy_snippets_xml` (if present) before writing any files in this chunk so
    /// malformed XML fails without partial writes for the chunk. Files written by earlier chunks (or
    /// earlier entries in a failing chunk) remain on disk and stay recorded in
    /// [`Self::written_relative_paths`] so callers can still run a best-effort `Reconcile`.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidInput`] if `clipy_snippets_xml` is malformed, or
    /// [`FoldclipError::Io`] / [`FoldclipError::WriteVerificationFailed`] /
    /// [`FoldclipError::SidecarSerialize`] on persistence or index scan failures.
    pub fn import_chunk(&mut self, request: &ExternalImportRequest) -> Result<(), FoldclipError> {
        let xml_groups = match request.clipy_snippets_xml.as_deref() {
            Some(xml) => parse_clipy_snippets_xml(xml)?,
            None => Vec::new(),
        };

        if !request.clips.is_empty() {
            let index = match &mut self.clip_index {
                Some(index) => index,
                None => {
                    let built = ZoneHashIndex::from_folder(&self.folder, &self.config)?;
                    self.clip_index.insert(built)
                }
            };
            clips::import_clips_with_index(
                &self.folder,
                &self.config,
                &request.clips,
                index,
                &mut self.execution,
            )?;
        }

        if !request.snippet_groups.is_empty() || !xml_groups.is_empty() {
            let index = match &mut self.snippet_index {
                Some(index) => index,
                None => {
                    let built = snippets::build_group_index(&self.folder)?;
                    self.snippet_index.insert(built)
                }
            };
            snippets::import_snippet_group_batches_with_index(
                &self.folder,
                &[&request.snippet_groups, &xml_groups],
                index,
                &mut self.execution,
            )?;
        }

        Ok(())
    }

    /// Consumes this session and returns the accumulated [`ExternalImportExecution`].
    #[must_use]
    pub fn into_execution(self) -> ExternalImportExecution {
        self.execution
    }
}
