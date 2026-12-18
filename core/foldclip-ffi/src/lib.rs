//! UniFFI bindings for `foldclip-core`.
//!
//! This crate is a thin bridge: every exported type mirrors a `foldclip-core` type one-to-one and
//! every method delegates to the core. No business logic lives here — file naming, dedup,
//! indexing, search and `Reconcile` all stay inside `foldclip-core`
//! (see `docs/adr/0002-rust-core-with-uniffi.md`).
//!
//! Entry point: [`CoreEngine::open`], which takes the absolute `Sync Folder` path, the absolute
//! `Local Cache` directory (never inside the `Sync Folder`) and a foreign [`CoreEventListener`].

uniffi::setup_scaffolding!();

mod engine;
mod error;
mod external_import_session;
mod listener;
mod types;

pub use engine::CoreEngine;
pub use error::CoreError;
pub use external_import_session::ExternalImportSession;
pub use listener::CoreEventListener;
pub use types::{
    ClearHistoryReport, ClipKind, ClipOrigin, ClipSummary, ClipWriteOutcome, ClipZone,
    ConfigSnapshot, ConfigWarning, CoreEvent, CreateSnippetGroupRequest, CreateSnippetRequest,
    DisplayConfig, ExternalImportClip, ExternalImportClipPayload, ExternalImportReport,
    ExternalImportRequest, ExternalImportSnippet, ExternalImportSnippetGroup, FoldGroup, GcReport,
    HistoryConfig, HistoryOverview, MovedClip, OrderUpdate, PromoteClipOutcome, PromoteSkipReason,
    SearchResults, SearchScope, SidecarOption, Snippet, SnippetGroup, SnippetGroupMove,
    SnippetMove, SnippetSummary, SyncConfig, SyncFolderStats, UpdateSnippetGroupRequest,
    UpdateSnippetRequest, WriteClipOptions, WrittenClip,
};

/// Returns the workspace version of the underlying `foldclip-core`.
#[uniffi::export]
pub fn core_version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

/// Returns the `config.toml` schema version supported by `foldclip-core`.
#[uniffi::export]
pub fn core_config_schema() -> u32 {
    foldclip_core::CURRENT_CONFIG_SCHEMA
}

/// Returns the placeholder title the core gives to snippets created from the App before the user
/// names them; like any title, saving a different one renames the file.
#[uniffi::export]
pub fn placeholder_snippet_title() -> String {
    foldclip_core::PLACEHOLDER_SNIPPET_TITLE.to_owned()
}

/// Resolves the `Sync Folder` path clients should open: `explicit` when given, otherwise the
/// `FOLDCLIP_SYNC_FOLDER` environment variable, otherwise `~/.config/foldclip`.
///
/// # Errors
///
/// Returns [`CoreError::InvalidInput`] if no home directory can be determined for the default.
#[uniffi::export]
pub fn resolve_sync_folder_path(explicit: Option<String>) -> Result<String, CoreError> {
    let resolved =
        foldclip_core::resolve_sync_folder_path(explicit.as_deref().map(std::path::Path::new))?;
    Ok(resolved.to_string_lossy().into_owned())
}

/// Returns the platform default `Sync Folder` path, ignoring `FOLDCLIP_SYNC_FOLDER`.
///
/// # Errors
///
/// Returns [`CoreError::InvalidInput`] if no home directory can be determined.
#[uniffi::export]
pub fn default_sync_folder_path() -> Result<String, CoreError> {
    let resolved = foldclip_core::default_sync_folder_path()?;
    Ok(resolved.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::{core_config_schema, core_version, resolve_sync_folder_path};

    #[test]
    fn exposes_non_empty_core_version_and_schema() {
        assert!(!core_version().is_empty());
        assert_eq!(core_config_schema(), 1);
    }

    #[test]
    fn explicit_sync_folder_path_wins_over_environment_and_default() {
        let resolved = resolve_sync_folder_path(Some("/tmp/foldclip-explicit".to_owned()))
            .expect("explicit path resolves without environment or home");
        assert_eq!(resolved, "/tmp/foldclip-explicit");
    }
}
