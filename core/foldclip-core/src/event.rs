//! Engine state-change events and the listener callback interface.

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
}

/// Callback interface for core state-change events.
///
/// Implementations must be safe to invoke from a background watcher thread. Callbacks should
/// return quickly and hand lengthy work off to their own event loop or UI dispatcher.
pub trait CoreEventListener: Send + Sync {
    /// Handles a single core event.
    fn on_event(&self, event: CoreEvent);
}
