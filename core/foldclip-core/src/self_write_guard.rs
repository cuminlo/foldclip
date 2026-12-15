//! `SelfWriteGuard` suppresses file-watcher events caused by the engine's own atomic writes.

use std::collections::HashMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::clip::{blake3_file_hex, to_posix_relative_path};
use crate::error::FoldclipError;
use crate::sync_folder::SyncFolder;

/// Duration for which a recorded self-write suppresses matching file-watcher events.
pub const SELF_WRITE_TTL: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, PartialEq, Eq)]
enum GuardExpectation {
    ContentHash(String),
    Deleted,
}

#[derive(Debug, Clone)]
struct GuardEntry {
    expectation: GuardExpectation,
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
        self.record_expectation_at(
            relative_path,
            GuardExpectation::ContentHash(content_hash.to_owned()),
            Instant::now(),
        );
    }

    /// Records a completed engine deletion so watcher feedback events are suppressed while the
    /// path stays absent within [`SELF_WRITE_TTL`].
    pub fn record_deletion(&self, relative_path: &str) {
        self.record_expectation_at(relative_path, GuardExpectation::Deleted, Instant::now());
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
    /// write whose content still matches on disk within the TTL, or a recorded engine deletion
    /// whose target path remains absent within the TTL.
    ///
    /// Expired entries are pruned. A hash mismatch, missing written file, or recreated deleted path
    /// removes the stale entry and returns `false` so the external change is processed normally.
    #[must_use]
    pub fn suppresses(&self, folder: &SyncFolder, relative_path: &str) -> bool {
        let key = normalize_key(relative_path);
        let expected = {
            let mut entries = self.lock_entries();
            prune_expired_locked(&mut entries, Instant::now());
            entries.get(&key).cloned()
        };
        let Some(entry) = expected else {
            return false;
        };

        let current_path = folder.root().join(relative_path);
        match &entry.expectation {
            GuardExpectation::ContentHash(expected_hash) => match blake3_file_hex(&current_path) {
                Ok(actual_hash) if actual_hash == *expected_hash => true,
                _ => {
                    self.remove_if_matching(&key, &entry.expectation);
                    false
                }
            },
            GuardExpectation::Deleted => match fs::symlink_metadata(&current_path) {
                Err(err) if err.kind() == ErrorKind::NotFound => true,
                _ => {
                    self.remove_if_matching(&key, &entry.expectation);
                    false
                }
            },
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

    fn remove_if_matching(&self, key: &str, expected: &GuardExpectation) {
        let mut entries = self.lock_entries();
        if entries
            .get(key)
            .is_some_and(|current| &current.expectation == expected)
        {
            entries.remove(key);
        }
    }

    fn record_expectation_at(
        &self,
        relative_path: &str,
        expectation: GuardExpectation,
        now: Instant,
    ) {
        let key = normalize_key(relative_path);
        self.lock_entries().insert(
            key,
            GuardEntry {
                expectation,
                recorded_at: now,
            },
        );
    }

    #[cfg(test)]
    fn record_at(&self, relative_path: &str, content_hash: &str, now: Instant) {
        self.record_expectation_at(
            relative_path,
            GuardExpectation::ContentHash(content_hash.to_owned()),
            now,
        );
    }

    #[cfg(test)]
    fn active_hash_at(&self, relative_path: &str, now: Instant) -> Option<String> {
        let key = normalize_key(relative_path);
        let mut entries = self.lock_entries();
        prune_expired_locked(&mut entries, now);
        match entries.get(&key).map(|entry| &entry.expectation) {
            Some(GuardExpectation::ContentHash(hash)) => Some(hash.clone()),
            _ => None,
        }
    }

    fn lock_entries(&self) -> MutexGuard<'_, HashMap<String, GuardEntry>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn normalize_key(relative_path: &str) -> String {
    let normalized = relative_path.replace('\\', "/");
    to_posix_relative_path(Path::new(&normalized))
}

fn prune_expired_locked(entries: &mut HashMap<String, GuardEntry>, now: Instant) {
    entries.retain(|_, entry| now.saturating_duration_since(entry.recorded_at) <= SELF_WRITE_TTL);
}

#[cfg(test)]
mod tests {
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
    fn deletion_suppresses_while_absent_and_clears_when_recreated_or_expired() {
        let temp = tempfile::tempdir().expect("temp dir");
        let folder = SyncFolder::init(temp.path()).expect("init sync folder");
        let guard = SelfWriteGuard::new();
        let rel = "history/2026-12-15/sample.txt";
        let abs = folder.root().join(rel);

        guard.record_deletion(rel);
        assert!(guard.suppresses(&folder, rel));

        fs::create_dir_all(abs.parent().expect("parent")).expect("create date dir");
        fs::write(&abs, b"recreated").expect("recreate file");
        assert!(!guard.suppresses(&folder, rel));

        // Once cleared by recreation, deleting again is no longer suppressed.
        fs::remove_file(&abs).expect("remove recreated file");
        assert!(!guard.suppresses(&folder, rel));

        // Expired deletion entries do not suppress.
        let past = Instant::now()
            .checked_sub(SELF_WRITE_TTL + Duration::from_millis(10))
            .expect("past instant");
        guard.record_expectation_at(rel, GuardExpectation::Deleted, past);
        assert!(!guard.suppresses(&folder, rel));
    }
}
