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
mod listener;
mod types;

pub use engine::CoreEngine;
pub use error::CoreError;
pub use listener::CoreEventListener;
pub use types::{
    ClipKind, ClipOrigin, ClipSummary, ClipWriteOutcome, ClipZone, CoreEvent,
    CreateSnippetGroupRequest, CreateSnippetRequest, FoldGroup, GcReport, HistoryOverview,
    MovedClip, OrderUpdate, SearchResults, SearchScope, SidecarOption, Snippet, SnippetGroup,
    SnippetSummary, SyncFolderStats, UpdateSnippetGroupRequest, UpdateSnippetRequest,
    WriteClipOptions, WrittenClip,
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

#[cfg(test)]
mod tests {
    use super::{core_config_schema, core_version};

    #[test]
    fn exposes_non_empty_core_version_and_schema() {
        assert!(!core_version().is_empty());
        assert_eq!(core_config_schema(), 1);
    }
}
