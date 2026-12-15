//! Debounced `Sync Folder` file watcher that reconciles external changes into `Local Cache` and
//! dispatches [`CoreEvent`] notifications.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use crate::clip::{
    is_supported_image_extension, is_supported_text_extension, parse_history_relative_path,
    to_posix_relative_path,
};
use crate::config::SyncConfig;
use crate::error::FoldclipError;
use crate::event::{emit_config_warnings, emit_zone_changes, CoreEvent, CoreEventListener};
use crate::local_cache::{
    ClearHistoryReport, GcReport, LocalCache, ReconcileReport, ReconcileWarningKind,
};

use crate::self_write_guard::SelfWriteGuard;
use crate::sync_folder::{
    is_syncthing_conflict, should_ignore_path, SyncFolder, CONFIG_FILE_NAME, HISTORY_DIR_NAME,
    PINNED_DIR_NAME, SNIPPETS_DIR_NAME,
};

/// Sliding-window debounce interval used to batch bursts of filesystem events.
pub const WATCH_DEBOUNCE: Duration = Duration::from_millis(300);

/// Delay after the first Reconcile before the startup garbage collection pass runs.
pub const GC_INITIAL_DELAY: Duration = Duration::from_secs(15);

/// Cumulative number of newly added History Clips that triggers one garbage collection pass.
pub const GC_ADDED_HISTORY_THRESHOLD: usize = 20;

enum WorkerMessage {
    Event(Result<Event, notify::Error>),
    HistoryClipAdded,
    Stop,
}

/// Handle to a running background `Sync Folder` watcher thread.
///
/// The watcher collects relevant filesystem events over a sliding [`WATCH_DEBOUNCE`] window,
/// suppresses engine self-writes via [`SelfWriteGuard`], reconciles the `Sync Folder` into
/// [`LocalCache`] in one batch, and dispatches [`CoreEvent`] notifications to the listener.
pub struct FileWatcher {
    folder: SyncFolder,
    cache: Arc<Mutex<LocalCache>>,
    guard: SelfWriteGuard,
    listener: Arc<dyn CoreEventListener>,
    stop_tx: Mutex<Option<Sender<WorkerMessage>>>,
    join_handle: Mutex<Option<JoinHandle<()>>>,
}

impl FileWatcher {
    /// Starts watching `folder` and reconciling external changes into `cache`.
    ///
    /// Initial `Reconcile` events and `config.toml` warnings are dispatched synchronously to
    /// `listener` before this function returns. Subsequent events are dispatched from the
    /// background watcher thread.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::Io`] if the platform watcher cannot be created, registered for
    /// recursive watching, or if the background thread cannot be spawned. Returns configuration
    /// or `Local Cache` errors if the initial `Reconcile` fails.
    pub fn start(
        folder: SyncFolder,
        mut cache: LocalCache,
        listener: Arc<dyn CoreEventListener>,
    ) -> Result<Self, FoldclipError> {
        let initial_config = SyncConfig::load_from_folder(folder.root())?;
        let initial_warnings = initial_config.warnings;
        let root = folder.root().to_path_buf();
        let watch_root = fs::canonicalize(&root).unwrap_or_else(|_| root.clone());
        let mut roots = vec![watch_root.clone()];
        if watch_root != root {
            roots.push(root);
        }

        let (tx, rx) = mpsc::channel();
        let event_tx = tx.clone();
        let mut watcher: RecommendedWatcher = notify::recommended_watcher(move |result| {
            let _ = event_tx.send(WorkerMessage::Event(result));
        })
        .map_err(notify_error)?;
        watcher
            .watch(&watch_root, RecursiveMode::Recursive)
            .map_err(notify_error)?;
        let initial_report = cache.reconcile(&folder, &initial_config.config)?;
        emit_zone_changes(listener.as_ref(), &initial_report);
        emit_config_warnings(listener.as_ref(), &initial_warnings);

        let folder_for_worker = folder.clone();
        let cache = Arc::new(Mutex::new(cache));
        let cache_for_worker = Arc::clone(&cache);
        let guard = SelfWriteGuard::new();
        let guard_for_worker = guard.clone();
        let listener_for_worker = Arc::clone(&listener);
        let context = WorkerContext {
            folder: folder_for_worker,
            cache: cache_for_worker,
            guard: guard_for_worker,
            listener: listener_for_worker,
            roots,
            config: initial_config.config,
            gc_deadline: Some(Instant::now() + GC_INITIAL_DELAY),
            history_added_since_gc: 0,
        };
        let join_handle = std::thread::Builder::new()
            .name("foldclip-file-watcher".to_owned())
            .spawn(move || context.run(rx, watcher))?;

        Ok(Self {
            folder,
            cache,
            guard,
            listener,
            stop_tx: Mutex::new(Some(tx)),
            join_handle: Mutex::new(Some(join_handle)),
        })
    }

    /// Returns a shared handle to the `Local Cache` updated by this watcher.
    #[must_use]
    pub fn cache(&self) -> Arc<Mutex<LocalCache>> {
        Arc::clone(&self.cache)
    }

    /// Returns a clone of the self-write guard used by this watcher.
    #[must_use]
    pub fn self_write_guard(&self) -> SelfWriteGuard {
        self.guard.clone()
    }

    /// Records an engine-originated write so the watcher suppresses its own feedback event.
    ///
    /// Call this immediately after atomically writing the file and updating the `Local Cache`
    /// with the resulting state. The guard stores the file's BLAKE3 hash so a later external
    /// change to the same path is still reconciled. Standard `History Clip` writes also advance
    /// the cumulative garbage collection counter.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::Io`] if the written file cannot be read for hashing.
    pub fn record_self_write(&self, relative_path: &str) -> Result<String, FoldclipError> {
        let hash = self.guard.record_file(&self.folder, relative_path)?;
        if is_standard_history_clip_path(relative_path) {
            let sender = self.stop_tx.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(tx) = sender.as_ref() {
                let _ = tx.send(WorkerMessage::HistoryClipAdded);
            }
        }
        Ok(hash)
    }

    /// Records an engine-originated deletion so the watcher suppresses its feedback event while
    /// the path stays absent.
    pub fn record_self_deletion(&self, relative_path: &str) {
        self.guard.record_deletion(relative_path);
    }

    /// Stops the background watcher thread and waits for it to exit. Idempotent: later calls are
    /// no-ops.
    ///
    /// The [`LocalCache`] and [`SelfWriteGuard`] stay usable; only filesystem observation ends.
    pub fn stop(&self) {
        let sender = self
            .stop_tx
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(tx) = sender {
            let _ = tx.send(WorkerMessage::Stop);
        }
        let handle = self
            .join_handle
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(handle) = handle {
            let _ = handle.join();
        }
    }

    /// Manually triggers `History Clip` garbage collection against the watcher's `Sync Folder`
    /// using its current effective configuration.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::Io`] or [`FoldclipError::LocalCache`] if the configuration
    /// cannot be loaded or garbage collection fails, or [`FoldclipError::InvalidConfig`] when
    /// the configuration is invalid.
    pub fn run_gc(&self) -> Result<GcReport, FoldclipError> {
        let loaded = SyncConfig::load_from_folder(self.folder.root())?;
        run_gc_with_listener(
            &self.folder,
            &self.cache,
            &loaded.config,
            self.listener.as_ref(),
        )
    }

    /// Deletes all `History Clip` files, paired `Sidecar` files, and emptied date directories under
    /// `history/`, clears `history` rows from the `Local Cache`, records self-deletions to prevent
    /// watcher feedback loops, and emits `CoreEvent::HistoryChanged` when any clip or cached
    /// history row was removed.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::Io`] on filesystem removal failures or
    /// [`FoldclipError::LocalCache`] on SQLite failures.
    pub fn clear_history(&self) -> Result<ClearHistoryReport, FoldclipError> {
        let (report, db_rows_removed) = {
            let mut cache_guard = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
            cache_guard.clear_history_with_guard(&self.folder, Some(&self.guard))?
        };
        let removed = report.clips_removed.max(db_rows_removed);
        if removed > 0 {
            self.listener.on_event(CoreEvent::HistoryChanged {
                added: 0,
                updated: 0,
                removed,
            });
        }
        Ok(report)
    }
}

impl Drop for FileWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

struct WorkerContext {
    folder: SyncFolder,
    cache: Arc<Mutex<LocalCache>>,
    guard: SelfWriteGuard,
    listener: Arc<dyn CoreEventListener>,
    roots: Vec<PathBuf>,
    config: SyncConfig,
    gc_deadline: Option<Instant>,
    history_added_since_gc: usize,
}

impl WorkerContext {
    fn run(mut self, rx: Receiver<WorkerMessage>, watcher: RecommendedWatcher) {
        let _watcher = watcher;
        let mut pending: BTreeSet<PathBuf> = BTreeSet::new();
        let mut deadline: Option<Instant> = None;

        loop {
            let now = Instant::now();
            if deadline.is_some_and(|flush_at| flush_at <= now) {
                let batch = std::mem::take(&mut pending);
                deadline = None;
                if let Some(report) = self.flush_batch(&batch) {
                    self.after_reconcile(&report);
                }
                continue;
            }
            if self.gc_deadline.is_some_and(|gc_at| gc_at <= now) {
                self.gc_deadline = None;
                self.history_added_since_gc = 0;
                self.run_gc_and_emit();
                continue;
            }

            let next_deadline = match (deadline, self.gc_deadline) {
                (Some(flush_at), Some(gc_at)) => Some(flush_at.min(gc_at)),
                (Some(flush_at), None) => Some(flush_at),
                (None, Some(gc_at)) => Some(gc_at),
                (None, None) => None,
            };
            let message = match next_deadline {
                None => match rx.recv() {
                    Ok(message) => message,
                    Err(_) => break,
                },
                Some(at) => {
                    let timeout = at.saturating_duration_since(Instant::now());
                    match rx.recv_timeout(timeout) {
                        Ok(message) => message,
                        Err(RecvTimeoutError::Timeout) => continue,
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
            };

            match message {
                WorkerMessage::Stop => break,
                WorkerMessage::Event(Ok(event)) => {
                    if matches!(event.kind, EventKind::Access(_)) {
                        continue;
                    }
                    let mut relevant = false;
                    for path in event.paths {
                        let Some(relative) = normalize_event_path(&self.roots, &path) else {
                            continue;
                        };
                        if is_relevant_relative_path(&relative) {
                            pending.insert(relative);
                            relevant = true;
                        }
                    }
                    if relevant {
                        deadline = Some(Instant::now() + WATCH_DEBOUNCE);
                    }
                }
                WorkerMessage::Event(Err(_)) => {}
                WorkerMessage::HistoryClipAdded => {
                    self.record_history_additions(1);
                }
            }
        }
    }

    fn after_reconcile(&mut self, report: &ReconcileReport) {
        self.record_history_additions(report.history_added);
    }

    fn record_history_additions(&mut self, added: usize) {
        self.history_added_since_gc = self.history_added_since_gc.saturating_add(added);
        if self.history_added_since_gc >= GC_ADDED_HISTORY_THRESHOLD {
            self.history_added_since_gc %= GC_ADDED_HISTORY_THRESHOLD;
            self.run_gc_and_emit();
        }
    }

    fn run_gc_and_emit(&mut self) {
        let _ = run_gc_with_listener(
            &self.folder,
            &self.cache,
            &self.config,
            self.listener.as_ref(),
        );
    }

    fn flush_batch(&mut self, pending: &BTreeSet<PathBuf>) -> Option<ReconcileReport> {
        let mut storage_changed = false;
        let mut config_changed = false;
        let mut conflicts: BTreeMap<String, String> = BTreeMap::new();
        let mut pending_rel_paths: Vec<String> = Vec::with_capacity(pending.len());

        for relative in pending {
            let relative_str = to_posix_relative_path(relative);
            if relative_str.is_empty() || self.guard.suppresses(&self.folder, &relative_str) {
                continue;
            }
            if relative.as_path() == Path::new(CONFIG_FILE_NAME) {
                config_changed = true;
                continue;
            }
            storage_changed = true;
            pending_rel_paths.push(relative_str.clone());
            if is_conflict_path(relative) && is_existing_file(&self.folder, relative) {
                conflicts
                    .entry(relative_str.clone())
                    .or_insert_with(|| conflict_message(&relative_str));
            }
        }

        if config_changed {
            if let Ok(loaded) = SyncConfig::load_from_folder(self.folder.root()) {
                self.config = loaded.config;
                emit_config_warnings(self.listener.as_ref(), &loaded.warnings);
            }
        }

        if !storage_changed {
            return None;
        }

        let reconcile_result = {
            let mut cache_guard = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
            cache_guard.reconcile(&self.folder, &self.config)
        };
        let mut reconcile_report = None;
        if let Ok(report) = reconcile_result {
            emit_zone_changes(self.listener.as_ref(), &report);
            for warning in &report.warnings {
                if warning.kind == ReconcileWarningKind::ConflictSnippet
                    && pending_touches(&pending_rel_paths, &warning.relative_path)
                {
                    conflicts
                        .entry(warning.relative_path.clone())
                        .or_insert_with(|| warning.message.clone());
                }
            }
            reconcile_report = Some(report);
        }

        for (relative_path, message) in conflicts {
            self.listener.on_event(CoreEvent::ConflictDetected {
                relative_path,
                message,
            });
        }
        reconcile_report
    }
}

fn run_gc_with_listener(
    folder: &SyncFolder,
    cache: &Mutex<LocalCache>,
    config: &SyncConfig,
    listener: &dyn CoreEventListener,
) -> Result<GcReport, FoldclipError> {
    let report = {
        let mut cache_guard = cache.lock().unwrap_or_else(PoisonError::into_inner);
        cache_guard.run_gc(folder, config)?
    };
    if report.clips_removed > 0 {
        listener.on_event(CoreEvent::HistoryChanged {
            added: 0,
            updated: 0,
            removed: report.clips_removed,
        });
    }
    Ok(report)
}

fn is_standard_history_clip_path(relative_path: &str) -> bool {
    let Some(parsed) = parse_history_relative_path(Path::new(relative_path)) else {
        return false;
    };
    is_supported_text_extension(&parsed.extension)
        || is_supported_image_extension(&parsed.extension)
}

fn normalize_event_path(roots: &[PathBuf], event_path: &Path) -> Option<PathBuf> {
    if event_path.is_absolute() {
        for root in roots {
            if let Ok(relative) = event_path.strip_prefix(root) {
                return non_empty_path(relative);
            }
        }
        None
    } else {
        non_empty_path(event_path)
    }
}

fn non_empty_path(path: &Path) -> Option<PathBuf> {
    if path.as_os_str().is_empty() {
        None
    } else {
        Some(path.to_path_buf())
    }
}

fn is_relevant_relative_path(path: &Path) -> bool {
    if should_ignore_path(path) {
        return false;
    }
    let mut components = path.components();
    let Some(Component::Normal(first)) = components.next() else {
        return false;
    };
    let Some(first) = first.to_str() else {
        return false;
    };
    if first == CONFIG_FILE_NAME {
        return components.next().is_none();
    }
    if first != HISTORY_DIR_NAME && first != PINNED_DIR_NAME && first != SNIPPETS_DIR_NAME {
        return false;
    }
    if is_syncthing_conflict(path) && first != SNIPPETS_DIR_NAME {
        return false;
    }
    components.all(|component| matches!(component, Component::Normal(_)))
}

fn is_existing_file(folder: &SyncFolder, relative: &Path) -> bool {
    folder.root().join(relative).is_file()
}

fn pending_touches(pending: &[String], relative_path: &str) -> bool {
    pending.iter().any(|pending_path| {
        relative_path == pending_path
            || relative_path
                .strip_prefix(pending_path)
                .is_some_and(|rest| rest.starts_with('/'))
    })
}

fn is_conflict_path(path: &Path) -> bool {
    let first_is_snippets = path
        .components()
        .next()
        .and_then(|component| match component {
            Component::Normal(segment) => segment.to_str(),
            _ => None,
        })
        .is_some_and(|first| first == SNIPPETS_DIR_NAME);
    first_is_snippets && path.components().count() > 1 && is_syncthing_conflict(path)
}

fn conflict_message(relative_path: &str) -> String {
    format!("Syncthing conflict copy detected under snippets/: {relative_path}")
}

fn notify_error(err: notify::Error) -> FoldclipError {
    FoldclipError::Io(std::io::Error::other(err))
}
