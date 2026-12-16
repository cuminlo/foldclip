//! Batch **External Import** pipeline for clips and snippets (including Clipy `snippets.xml`).
//!
//! Validates payloads, deduplicates clips by BLAKE3 digest, merges `Snippet Group` directories by
//! name, deduplicates or suffixes colliding `Snippet` titles, and writes all files atomically
//! inside the `Sync Folder`.

mod clips;
mod clipy_xml;
mod snippets;

pub use clipy_xml::parse_clipy_snippets_xml;

use crate::clip::SidecarOption;
use crate::config::SyncConfig;
use crate::error::FoldclipError;
use crate::model::ClipZone;
use crate::sync_folder::SyncFolder;

/// Payload of a single externally imported `Clip`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExternalImportClipPayload {
    /// UTF-8 plain text clip.
    Text(String),
    /// Encoded image clip bytes (PNG / JPEG / WebP / GIF).
    Image(Vec<u8>),
}

/// One externally imported `History Clip` or `Pinned Clip`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalImportClip {
    /// Target storage zone (`ClipZone::History` or `ClipZone::Pinned`).
    pub zone: ClipZone,
    /// Text or image bytes.
    pub payload: ExternalImportClipPayload,
    /// Original UTC creation timestamp in milliseconds (`None` falls back to current UTC time).
    pub created_at_ms: Option<i64>,
    /// Optional `Sidecar` origin metadata.
    pub sidecar: SidecarOption,
}

/// One externally imported `Snippet` inside a group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalImportSnippet {
    /// Display title of the snippet.
    pub title: String,
    /// Exact UTF-8 static paste body (leading/trailing whitespace preserved).
    pub body: String,
    /// Optional 1-based display sort order.
    pub order: Option<i32>,
    /// Whether the snippet is enabled.
    pub enabled: bool,
}

/// One externally imported `Snippet Group` containing ordered snippets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalImportSnippetGroup {
    /// Display name of the snippet group.
    pub name: String,
    /// Optional 1-based display sort order.
    pub order: Option<i32>,
    /// Whether the group is enabled.
    pub enabled: bool,
    /// Ordered snippets belonging to this group.
    pub snippets: Vec<ExternalImportSnippet>,
}

/// Input batch for [`import_external_batch`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExternalImportRequest {
    /// History and pinned clips to import.
    pub clips: Vec<ExternalImportClip>,
    /// Structured snippet groups to import.
    pub snippet_groups: Vec<ExternalImportSnippetGroup>,
    /// Optional raw Clipy `snippets.xml` document to parse and import.
    pub clipy_snippets_xml: Option<String>,
}

/// Summary counters produced by [`import_external_batch`] and `CoreEngine::import_external_batch`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct ExternalImportReport {
    /// Newly written `History Clip` files.
    pub history_clips_imported: usize,
    /// Newly written `Pinned Clip` files.
    pub pinned_clips_imported: usize,
    /// Clips skipped because an identical BLAKE3 hash already existed.
    pub clips_deduplicated: usize,
    /// Clips skipped due to oversized payloads, invalid images, or invalid timestamps.
    pub clips_skipped: usize,
    /// Newly created `Snippet Group` directories.
    pub snippet_groups_created: usize,
    /// Existing same-named `Snippet Group` directories merged into.
    pub snippet_groups_merged: usize,
    /// Newly written `Snippet` files.
    pub snippets_imported: usize,
    /// Snippets skipped because an identical title and body already existed in the target group.
    pub snippets_deduplicated: usize,
    /// Snippets skipped due to blank group names or empty title+body.
    pub snippets_skipped: usize,
    /// `History Clip` entries pruned by post-import retention GC (populated by `CoreEngine`).
    pub history_clips_pruned_by_gc: usize,
}

/// Result of [`import_external_batch`], including the report and all newly written relative paths.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExternalImportExecution {
    /// Summary counts of imported, merged, deduplicated, and skipped entries.
    pub report: ExternalImportReport,
    /// `Sync Folder`-relative POSIX paths of all written clip, sidecar, and snippet files.
    pub written_relative_paths: Vec<String>,
}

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

    let mut report = ExternalImportReport::default();
    let mut written_relative_paths = Vec::new();

    clips::import_clips(
        folder,
        config,
        &request.clips,
        &mut report,
        &mut written_relative_paths,
    )?;

    let mut all_groups = Vec::with_capacity(request.snippet_groups.len() + xml_groups.len());
    all_groups.extend(request.snippet_groups.iter().cloned());
    all_groups.extend(xml_groups);

    snippets::import_snippet_groups(
        folder,
        &all_groups,
        &mut report,
        &mut written_relative_paths,
    )?;

    Ok(ExternalImportExecution {
        report,
        written_relative_paths,
    })
}
