//! Engine state-change events, the listener callback interface and event dispatchers.

use crate::config::ConfigWarning;
use crate::local_cache::{ReconcileReport, SyncAutoCopyCandidate};

/// State-change event dispatched by the core engine after `Local Cache` updates or configuration
/// warnings are detected.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum CoreEvent {
    /// One or more `History Clip` records were added, updated, or removed.
    HistoryChanged {
        /// Number of newly indexed `History Clip` records.
        added: usize,
        /// Number of re-indexed `History Clip` records.
        updated: usize,
        /// Number of removed `History Clip` records.
        removed: usize,
    },
    /// One or more `Pinned Clip` records were added, updated, or removed.
    PinnedChanged {
        /// Number of newly indexed `Pinned Clip` records.
        added: usize,
        /// Number of re-indexed `Pinned Clip` records.
        updated: usize,
        /// Number of removed `Pinned Clip` records.
        removed: usize,
    },
    /// One or more `Snippet` records were added, updated, or removed.
    SnippetsChanged {
        /// Number of newly indexed `Snippet` records.
        added: usize,
        /// Number of re-indexed `Snippet` records.
        updated: usize,
        /// Number of removed `Snippet` records.
        removed: usize,
    },
    /// A Syncthing conflict copy was detected under `snippets/`.
    ConflictDetected {
        /// Path relative to the `Sync Folder` root (POSIX `/` separators).
        relative_path: String,
        /// Human-readable diagnostic message.
        message: String,
    },
    /// `config.toml` could not be parsed or contained invalid fields and fell back to defaults.
    ConfigWarning {
        /// Dotted config field path (for example `history.max_items` or `config.toml`).
        field: String,
        /// Human-readable description of the fallback behavior.
        message: String,
    },
    /// A newly synced `History Clip` became the newest history item during a runtime `Reconcile`.
    ///
    /// Only emitted by runtime `Reconcile` paths when the newest `History Clip` in history order
    /// is one of the clips added in that batch. Never emitted for startup baselines, local writes,
    /// External Import, pin/delete/GC, or `File Clip`s.
    SyncAutoCopyCandidate {
        /// Path relative to the `Sync Folder` root (POSIX `/` separators).
        relative_path: String,
        /// Creation timestamp recorded for the candidate, in Unix milliseconds.
        created_at_ms: i64,
        /// Payload kind (`Text` or `Image`); `File` is never emitted.
        kind: crate::model::ClipKind,
    },
}

/// Callback interface for core state-change events.
///
/// Implementations must be safe to invoke from a background watcher thread and synchronously from
/// mutating engine calls. Callbacks must dispatch work asynchronously (never synchronously blocking
/// on a thread that may call `FileWatcher::stop()` or `FoldclipEngine::close()`, such as a UI
/// main thread / main looper), otherwise shutdown can deadlock while joining the watcher thread.
pub trait CoreEventListener: Send + Sync {
    /// Handles a single core event.
    fn on_event(&self, event: CoreEvent);
}

/// Dispatches one [`CoreEvent`] per clip zone whose counts changed in `report`.
///
/// Shared by the watcher thread and long-running embedders (for example `foldclip-ffi`) so every
/// `Reconcile` produces the same event stream.
pub fn emit_zone_changes(listener: &dyn CoreEventListener, report: &ReconcileReport) {
    if report.history_added + report.history_updated + report.history_removed > 0 {
        listener.on_event(CoreEvent::HistoryChanged {
            added: report.history_added,
            updated: report.history_updated,
            removed: report.history_removed,
        });
    }
    if report.pinned_added + report.pinned_updated + report.pinned_removed > 0 {
        listener.on_event(CoreEvent::PinnedChanged {
            added: report.pinned_added,
            updated: report.pinned_updated,
            removed: report.pinned_removed,
        });
    }
    if report.snippets_added + report.snippets_updated + report.snippets_removed > 0 {
        listener.on_event(CoreEvent::SnippetsChanged {
            added: report.snippets_added,
            updated: report.snippets_updated,
            removed: report.snippets_removed,
        });
    }
}

/// Dispatches [`CoreEvent::SyncAutoCopyCandidate`] when a runtime `Reconcile` produced one.
pub fn emit_sync_auto_copy_candidate(
    listener: &dyn CoreEventListener,
    candidate: Option<&SyncAutoCopyCandidate>,
) {
    if let Some(candidate) = candidate {
        listener.on_event(CoreEvent::SyncAutoCopyCandidate {
            relative_path: candidate.relative_path.clone(),
            created_at_ms: candidate.created_at_ms,
            kind: candidate.kind,
        });
    }
}

/// Dispatches one [`CoreEvent::ConfigWarning`] per entry in `warnings`.
pub fn emit_config_warnings(listener: &dyn CoreEventListener, warnings: &[ConfigWarning]) {
    for warning in warnings {
        listener.on_event(CoreEvent::ConfigWarning {
            field: warning.field.clone(),
            message: warning.message.clone(),
        });
    }
}
