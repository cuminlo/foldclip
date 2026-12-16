//! Batch **External Import** pipeline for clips and snippets (including Clipy `snippets.xml`).
//!
//! Validates payloads, deduplicates clips by BLAKE3 digest, merges `Snippet Group` directories by
//! name, deduplicates or suffixes colliding `Snippet` titles, and writes all files atomically
//! inside the `Sync Folder`.

mod clips;
mod clipy_xml;
mod snippets;
mod types;

pub use clipy_xml::parse_clipy_snippets_xml;
pub use types::{
    ExternalImportClip, ExternalImportClipPayload, ExternalImportExecution, ExternalImportReport,
    ExternalImportRequest, ExternalImportSnippet, ExternalImportSnippetGroup,
};

use crate::config::SyncConfig;
use crate::error::FoldclipError;
use crate::sync_folder::SyncFolder;

/// Validates and persists a batch of externally imported clips, snippet groups, and optional
/// Clipy `snippets.xml` content to `folder`.
///
/// Parses `request.clipy_snippets_xml` (if present) before writing any files to disk so invalid XML
/// fails without partial writes.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidInput`] if `clipy_snippets_xml` is malformed, or
/// [`FoldclipError::Io`] / [`FoldclipError::WriteVerificationFailed`] /
/// [`FoldclipError::SidecarSerialize`] on persistence failures.
pub fn import_external_batch(
    folder: &SyncFolder,
    config: &SyncConfig,
    request: &ExternalImportRequest,
) -> Result<ExternalImportExecution, FoldclipError> {
    let xml_groups = match request.clipy_snippets_xml.as_deref() {
        Some(xml) => parse_clipy_snippets_xml(xml)?,
        None => Vec::new(),
    };

    let mut execution = ExternalImportExecution::new();
    clips::import_clips(folder, config, &request.clips, &mut execution)?;
    snippets::import_snippet_group_batches(
        folder,
        &[&request.snippet_groups, &xml_groups],
        &mut execution,
    )?;

    Ok(execution)
}
