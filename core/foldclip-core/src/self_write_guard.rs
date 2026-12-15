//! `SelfWriteGuard` suppresses file-watcher events caused by the engine's own atomic writes.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::clip::{blake3_file_hex, to_posix_relative_path};
use crate::error::FoldclipError;
use crate::sync_folder::SyncFolder;

/// Duration for which a recorded self-write suppresses matching file-watcher events.
pub const SELF_WRITE_TTL: Duration = Duration::from_secs(3);

#[derive(Debug, Clone)]
struct GuardEntry {
    content_hash: String,
    recorded_at: Instant,
}

/// Content-hash cache of engine-originated writes used to suppress watcher feedback loops.
///
/// Entries are keyed by `Sync Folder`-relative path and store the BLAKE3 hex digest observed
/// after the engine's write plus the recording timestamp. A watcher event is suppressed only when
/// the current on-disk content still hashes to the recorded digest within [`SELF_WRITE_TTL`].
#[derive(Debug, Clone, Default)]
pub struct SelfWriteGuard {
    entries: Arc<Mutex<HashMap<String, GuardEntry>>>,
}

impl SelfWriteGuard {
    /// Creates an empty `SelfWriteGuard`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a completed engine write using an already-computed BLAKE3 hash.
    pub fn record(&self, relative_path: &str, content_hash: &str) {
        self.record_at(relative_path, content_hash, Instant::now());
    }

    /// Computes the BLAKE3 hash of the written file and records it for suppression.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::Io`] if the file cannot be opened or read.
    pub fn record_file(
        &self,
        folder: &SyncFolder,
        relative_path: &str,
    ) -> Result<String, FoldclipError> {
        let content_hash = blake3_file_hex(&folder.root().join(relative_path))?;
        self.record(relative_path, &content_hash);
        Ok(content_hash)
    }

    /// Returns `true` when a watcher event for `relative_path` is caused by a recorded engine
    /// write whose content still matches on disk within the TTL.
    ///
    /// Directory events for an ancestor directory of an active write are also suppressed while
    /// that directory exists, because creating a clip's date directory or a snippet group directory
    /// emits separate directory events that belong to the same engine write. Expired entries are
    /// pruned. A hash mismatch or missing file removes the stale entry and returns `false` so the
    /// external change is processed normally.
    #[must_use]
    pub fn suppresses(&self, folder: &SyncFolder, relative_path: &str) -> bool {
        let key = normalize_key(relative_path);
        let (expected_hash, covers_directory) = {
            let mut entries = self.lock_entries();
            prune_expired_locked(&mut entries, Instant::now());
            let entry = entries.get(&key).cloned();
            let covers_directory = entry.is_none()
                && entries
                    .keys()
                    .any(|entry_key| is_descendant_key(entry_key, &key));
            (entry, covers_directory)
        };
        let Some(entry) = expected_hash else {
            return covers_directory && folder.root().join(relative_path).is_dir();
        };

        let current_path = folder.root().join(relative_path);
        match blake3_file_hex(&current_path) {
            Ok(actual_hash) if actual_hash == entry.content_hash => true,
            _ => {
                let mut entries = self.lock_entries();
                if entries
                    .get(&key)
                    .is_some_and(|current| current.content_hash == entry.content_hash)
                {
                    entries.remove(&key);
                }
                false
            }
        }
    }

    /// Removes all expired entries.
    pub fn prune_expired(&self) {
        let mut entries = self.lock_entries();
        prune_expired_locked(&mut entries, Instant::now());
    }

    /// Removes all recorded entries.
    pub fn clear(&self) {
        self.lock_entries().clear();
    }

    fn record_at(&self, relative_path: &str, content_hash: &str, now: Instant) {
        let key = normalize_key(relative_path);
        self.lock_entries().insert(
            key,
            GuardEntry {
                content_hash: content_hash.to_owned(),
                recorded_at: now,
            },
        );
    }

    #[cfg(test)]
    fn active_hash_at(&self, relative_path: &str, now: Instant) -> Option<String> {
        let key = normalize_key(relative_path);
        let mut entries = self.lock_entries();
        prune_expired_locked(&mut entries, now);
        entries.get(&key).map(|entry| entry.content_hash.clone())
    }

    fn lock_entries(&self) -> MutexGuard<'_, HashMap<String, GuardEntry>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn normalize_key(relative_path: &str) -> String {
    let normalized = relative_path.replace('\\', "/");
    to_posix_relative_path(Path::new(&normalized))
}

fn is_descendant_key(entry_key: &str, directory_key: &str) -> bool {
    entry_key
        .strip_prefix(directory_key)
        .is_some_and(|rest| rest.starts_with('/'))
}

fn prune_expired_locked(entries: &mut HashMap<String, GuardEntry>, now: Instant) {
    entries.retain(|_, entry| now.saturating_duration_since(entry.recorded_at) <= SELF_WRITE_TTL);
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn entry_is_active_until_ttl_elapses() {
        let guard = SelfWriteGuard::new();
        let now = Instant::now();
        guard.record_at("history/2026-12-15/sample.txt", "abc123", now);

        assert_eq!(
            guard.active_hash_at("history/2026-12-15/sample.txt", now + SELF_WRITE_TTL),
            Some("abc123".to_owned())
        );
        assert_eq!(
            guard.active_hash_at(
                "history/2026-12-15/sample.txt",
                now + SELF_WRITE_TTL + Duration::from_millis(1)
            ),
            None
        );
    }

    #[test]
    fn keys_normalize_to_posix_separators() {
        let guard = SelfWriteGuard::new();
        let now = Instant::now();
        guard.record_at("history\\2026-12-15\\sample.txt", "abc123", now);

        assert_eq!(
            guard.active_hash_at("history/2026-12-15/sample.txt", now),
            Some("abc123".to_owned())
        );
    }

    #[test]
    fn suppresses_only_ancestor_directory_events_for_active_writes() {
        let temp = tempfile::tempdir().expect("create temp dir");
        let folder = SyncFolder::init(temp.path()).expect("init sync folder");
        let clip_dir = folder.history_dir().join("2026-12-15");
        fs::create_dir_all(&clip_dir).expect("create clip directory");
        let sibling_dir = folder.history_dir().join("2026");
        fs::create_dir_all(&sibling_dir).expect("create prefix-sharing directory");

        let guard = SelfWriteGuard::new();
        guard.record("history/2026-12-15/sample.txt", "abc123");

        assert!(guard.suppresses(&folder, "history/2026-12-15"));
        assert!(!guard.suppresses(&folder, "history/2026"));
        assert!(!guard.suppresses(&folder, "history"));
    }
}
