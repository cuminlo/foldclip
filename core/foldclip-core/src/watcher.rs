//! Debounced `Sync Folder` file watcher that reconciles external changes into `Local Cache` and
//! dispatches [`CoreEvent`] notifications.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use crate::clip::{
    current_utc_millis, is_supported_image_extension, is_supported_text_extension,
    parse_history_relative_path, to_posix_relative_path,
};
use crate::config::SyncConfig;
use crate::error::FoldclipError;
use crate::event::{
    emit_config_warnings, emit_sync_auto_copy_candidate, emit_zone_changes, CoreEvent,
    CoreEventListener,
};
#[cfg(not(test))]
use crate::local_cache::reconcile_split;
#[cfg(test)]
use crate::local_cache::reconcile_split_with_hooks;
use crate::local_cache::{
    run_gc_split, ClearHistoryReport, GcReport, LocalCache, ReconcileReport, ReconcileWarningKind,
    RECONCILE_BATCH_SIZE,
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

/// Periodic idle fallback interval for background `Reconcile` when no reconcile completed recently.
pub const IDLE_RECONCILE_INTERVAL: Duration = Duration::from_secs(5 * 60);

enum WorkerMessage {
    Event(Result<Event, notify::Error>),
    HistoryClipAdded,
    RequestReconcile,
    Stop,
}

#[cfg(test)]
type ReconcileTestHook = Arc<dyn Fn() + Send + Sync>;

/// Handle to a running background `Sync Folder` watcher thread.
///
/// The watcher collects relevant filesystem events over a sliding [`WATCH_DEBOUNCE`] window,
/// suppresses engine self-writes via [`SelfWriteGuard`], runs split-phase non-blocking
/// `Reconcile` on a single-flight background queue with a 5-minute idle fallback, and dispatches
/// [`CoreEvent`] notifications to the listener.
pub struct FileWatcher {
    folder: SyncFolder,
    cache: Arc<Mutex<LocalCache>>,
    guard: SelfWriteGuard,
    listener: Arc<dyn CoreEventListener>,
    stop_tx: Mutex<Option<Sender<WorkerMessage>>>,
    join_handle: Mutex<Option<JoinHandle<()>>>,
    stop_flag: Arc<AtomicBool>,
    request_queued: Arc<AtomicBool>,
    last_reconcile_completed_at: Arc<Mutex<Instant>>,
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
        cache: LocalCache,
        listener: Arc<dyn CoreEventListener>,
    ) -> Result<Self, FoldclipError> {
        Self::start_internal(
            folder,
            cache,
            listener,
            IDLE_RECONCILE_INTERVAL,
            #[cfg(test)]
            None,
        )
    }

    fn start_internal(
        folder: SyncFolder,
        mut cache: LocalCache,
        listener: Arc<dyn CoreEventListener>,
        idle_interval: Duration,
        #[cfg(test)] test_hook: Option<ReconcileTestHook>,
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
        let stop_flag = Arc::new(AtomicBool::new(false));
        let request_queued = Arc::new(AtomicBool::new(false));
        let last_reconcile_completed_at = Arc::new(Mutex::new(Instant::now()));

        let context = WorkerContext {
            folder: folder_for_worker,
            cache: cache_for_worker,
            guard: guard_for_worker,
            listener: listener_for_worker,
            roots,
            config: initial_config.config,
            gc_deadline: Some(Instant::now() + GC_INITIAL_DELAY),
            history_added_since_gc: 0,
            idle_interval,
            stop_flag: Arc::clone(&stop_flag),
            request_queued: Arc::clone(&request_queued),
            last_reconcile_completed_at: Arc::clone(&last_reconcile_completed_at),
            #[cfg(test)]
            test_hook,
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
            stop_flag,
            request_queued,
            last_reconcile_completed_at,
        })
    }

    /// Enqueues a non-blocking background `Reconcile` on the watcher's single-flight queue and
    /// returns immediately. Duplicate requests while a scan is queued or running are coalesced
    /// into at most one follow-up pass.
    pub fn request_reconcile(&self) {
        if self.stop_flag.load(Ordering::Acquire) {
            return;
        }
        if self.request_queued.swap(true, Ordering::AcqRel) {
            return;
        }
        let sender = self.stop_tx.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(tx) = sender.as_ref() {
            if tx.send(WorkerMessage::RequestReconcile).is_err() {
                self.request_queued.store(false, Ordering::Release);
            }
        } else {
            self.request_queued.store(false, Ordering::Release);
        }
    }

    /// Records that a synchronous `Reconcile` completed now so the periodic idle fallback skips
    /// redundant scanning while active reconciles are occurring.
    pub fn note_reconcile_completed(&self) {
        let mut last = self
            .last_reconcile_completed_at
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *last = Instant::now();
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
            self.note_history_clip_added();
        }
        Ok(hash)
    }

    /// Advances the cumulative garbage collection counter for a newly added history clip
    /// (including local-only `File Clip` entries that bypass `Sync Folder` self-write tracking).
    pub(crate) fn note_history_clip_added(&self) {
        let sender = self.stop_tx.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(tx) = sender.as_ref() {
            let _ = tx.send(WorkerMessage::HistoryClipAdded);
        }
    }

    #[cfg(test)]
    pub(crate) fn inject_watcher_error(&self, err: notify::Error) {
        let sender = self.stop_tx.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(tx) = sender.as_ref() {
            let _ = tx.send(WorkerMessage::Event(Err(err)));
        }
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
        self.stop_flag.store(true, Ordering::Release);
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
            Some(&self.guard),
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
    idle_interval: Duration,
    stop_flag: Arc<AtomicBool>,
    request_queued: Arc<AtomicBool>,
    last_reconcile_completed_at: Arc<Mutex<Instant>>,
    #[cfg(test)]
    test_hook: Option<ReconcileTestHook>,
}

struct LoopState {
    pending_paths: BTreeSet<PathBuf>,
    debounce_deadline: Option<Instant>,
    idle_deadline: Instant,
    reconcile_pending: bool,
    pending_config_reload: bool,
    emit_config_warnings_on_reload: bool,
    stopped: bool,
}

impl LoopState {
    fn take_reload_flags(&mut self) -> (bool, bool) {
        let reload = self.pending_config_reload;
        let emit_warnings = self.emit_config_warnings_on_reload;
        self.pending_config_reload = false;
        self.emit_config_warnings_on_reload = false;
        (reload, emit_warnings)
    }
}

struct PendingBatchMetadata {
    storage_changed: bool,
    config_changed: bool,
    conflicts: BTreeMap<String, String>,
    pending_rel_paths: Vec<String>,
}

impl WorkerContext {
    fn run(mut self, rx: Receiver<WorkerMessage>, watcher: RecommendedWatcher) {
        let _watcher = watcher;
        let mut state = LoopState {
            pending_paths: BTreeSet::new(),
            debounce_deadline: None,
            idle_deadline: Instant::now() + self.idle_interval,
            reconcile_pending: false,
            pending_config_reload: false,
            emit_config_warnings_on_reload: false,
            stopped: false,
        };

        while !state.stopped {
            let now = Instant::now();
            if state
                .debounce_deadline
                .is_some_and(|flush_at| flush_at <= now)
            {
                self.drain_ready_messages(&rx, &mut state);
                if state.stopped {
                    break;
                }
                let batch = std::mem::take(&mut state.pending_paths);
                state.debounce_deadline = None;
                self.flush_pending_batch(&batch, false, &mut state);
                continue;
            }

            if state.reconcile_pending {
                self.drain_ready_messages(&rx, &mut state);
                if state.stopped {
                    break;
                }
                let batch = std::mem::take(&mut state.pending_paths);
                state.debounce_deadline = None;
                state.reconcile_pending = false;
                self.flush_pending_batch(&batch, true, &mut state);
                continue;
            }

            if state.idle_deadline <= now {
                state.idle_deadline = now + self.idle_interval;
                let last_completed = *self
                    .last_reconcile_completed_at
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                if now.saturating_duration_since(last_completed) >= self.idle_interval {
                    state.reconcile_pending = true;
                    state.pending_config_reload = true;
                }
                continue;
            }

            if self.gc_deadline.is_some_and(|gc_at| gc_at <= now) {
                self.gc_deadline = None;
                self.history_added_since_gc = 0;
                self.run_gc_and_emit();
                continue;
            }

            let next_deadline = self.next_wake_deadline(&state);
            let timeout = next_deadline.saturating_duration_since(Instant::now());
            let message = match rx.recv_timeout(timeout) {
                Ok(message) => message,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
            };
            self.handle_message(message, &mut state);
        }
    }

    fn next_wake_deadline(&self, state: &LoopState) -> Instant {
        let mut next = state.idle_deadline;
        if let Some(flush_at) = state.debounce_deadline {
            next = next.min(flush_at);
        }
        if let Some(gc_at) = self.gc_deadline {
            next = next.min(gc_at);
        }
        next
    }

    fn drain_ready_messages(&mut self, rx: &Receiver<WorkerMessage>, state: &mut LoopState) {
        while !state.stopped {
            match rx.try_recv() {
                Ok(message) => self.handle_message(message, state),
                Err(_) => break,
            }
        }
    }

    fn handle_message(&mut self, message: WorkerMessage, state: &mut LoopState) {
        match message {
            WorkerMessage::Stop => {
                state.stopped = true;
            }
            WorkerMessage::Event(Ok(event)) => {
                if matches!(event.kind, EventKind::Access(_)) {
                    return;
                }
                let mut relevant = false;
                for path in event.paths {
                    let Some(relative) = normalize_event_path(&self.roots, &path) else {
                        continue;
                    };
                    if is_relevant_relative_path(&relative) {
                        state.pending_paths.insert(relative);
                        relevant = true;
                    }
                }
                if relevant {
                    state.debounce_deadline = Some(Instant::now() + WATCH_DEBOUNCE);
                }
            }
            WorkerMessage::Event(Err(err)) => {
                eprintln!(
                    "foldclip-core: file watcher error, scheduling fallback reconcile: {err}"
                );
                state.reconcile_pending = true;
                state.pending_config_reload = true;
            }
            WorkerMessage::HistoryClipAdded => {
                self.record_history_additions(1);
            }
            WorkerMessage::RequestReconcile => {
                self.request_queued.store(false, Ordering::Release);
                state.reconcile_pending = true;
                state.pending_config_reload = true;
                state.emit_config_warnings_on_reload = true;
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
        self.reload_config_if_needed(false);
        let _ = run_gc_with_listener(
            &self.folder,
            &self.cache,
            &self.config,
            Some(&self.guard),
            self.listener.as_ref(),
        );
    }

    fn reload_config_if_needed(&mut self, emit_warnings: bool) {
        if let Ok(loaded) = SyncConfig::load_from_folder(self.folder.root()) {
            self.config = loaded.config;
            if emit_warnings {
                emit_config_warnings(self.listener.as_ref(), &loaded.warnings);
            }
        }
    }

    fn collect_pending_metadata(&self, pending: &BTreeSet<PathBuf>) -> PendingBatchMetadata {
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

        PendingBatchMetadata {
            storage_changed,
            config_changed,
            conflicts,
            pending_rel_paths,
        }
    }

    fn flush_pending_batch(
        &mut self,
        pending: &BTreeSet<PathBuf>,
        force_reconcile: bool,
        state: &mut LoopState,
    ) {
        let meta = self.collect_pending_metadata(pending);
        let force = force_reconcile || state.reconcile_pending;
        if force {
            state.reconcile_pending = false;
            let (reload, emit_warnings) = state.take_reload_flags();
            if meta.config_changed {
                self.reload_config_if_needed(true);
            } else if reload {
                self.reload_config_if_needed(emit_warnings);
            }
        } else if meta.config_changed {
            self.reload_config_if_needed(true);
        }

        if !meta.storage_changed && !force {
            return;
        }

        self.execute_split_reconcile(&meta.pending_rel_paths, meta.conflicts, state);
    }

    fn execute_split_reconcile(
        &mut self,
        pending_rel_paths: &[String],
        mut conflicts: BTreeMap<String, String>,
        state: &mut LoopState,
    ) {
        #[cfg(not(test))]
        let reconcile_result = reconcile_split(
            &self.cache,
            &self.folder,
            &self.config,
            RECONCILE_BATCH_SIZE,
            Some(&self.stop_flag),
        );
        #[cfg(test)]
        let reconcile_result = {
            let hook = self.test_hook.as_ref();
            let on_snapshot = || {
                if let Some(h) = hook {
                    h();
                }
            };
            reconcile_split_with_hooks(
                &self.cache,
                &self.folder,
                &self.config,
                RECONCILE_BATCH_SIZE,
                Some(&self.stop_flag),
                &on_snapshot,
                &|_| {},
            )
        };

        if let Ok(outcome) = reconcile_result {
            emit_zone_changes(self.listener.as_ref(), &outcome.report);
            emit_sync_auto_copy_candidate(self.listener.as_ref(), outcome.sync_auto_copy.as_ref());
            for warning in &outcome.report.warnings {
                if warning.kind == ReconcileWarningKind::ConflictSnippet
                    && pending_touches(pending_rel_paths, &warning.relative_path)
                {
                    conflicts
                        .entry(warning.relative_path.clone())
                        .or_insert_with(|| warning.message.clone());
                }
            }
            self.after_reconcile(&outcome.report);

            if outcome.aborted_stale {
                if !self.stop_flag.load(Ordering::Acquire) {
                    state.reconcile_pending = true;
                }
            } else {
                let mut last = self
                    .last_reconcile_completed_at
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                *last = Instant::now();
            }
        }

        for (relative_path, message) in conflicts {
            self.listener.on_event(CoreEvent::ConflictDetected {
                relative_path,
                message,
            });
        }
    }
}

fn run_gc_with_listener(
    folder: &SyncFolder,
    cache: &Mutex<LocalCache>,
    config: &SyncConfig,
    guard: Option<&SelfWriteGuard>,
    listener: &dyn CoreEventListener,
) -> Result<GcReport, FoldclipError> {
    let report = run_gc_split(cache, folder, config, current_utc_millis()?, guard)?;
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

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Condvar, Mutex, PoisonError};
    use std::time::Duration;

    use tempfile::TempDir;

    use super::{FileWatcher, ReconcileTestHook, IDLE_RECONCILE_INTERVAL};
    use crate::event::{CoreEvent, CoreEventListener};
    use crate::local_cache::LocalCache;
    use crate::sync_folder::SyncFolder;

    struct NoopListener;
    impl CoreEventListener for NoopListener {
        fn on_event(&self, _event: CoreEvent) {}
    }

    #[test]
    fn single_flight_coalesces_concurrent_request_reconcile_calls() {
        let sync_temp = TempDir::new().expect("sync temp");
        let cache_temp = TempDir::new().expect("cache temp");
        let folder = SyncFolder::init(sync_temp.path()).expect("init sync");
        let cache = LocalCache::open(&folder, cache_temp.path()).expect("open cache");

        let count = Arc::new(AtomicUsize::new(0));
        let gate_pair = Arc::new((Mutex::new((false, false)), Condvar::new()));

        let count_hook = Arc::clone(&count);
        let gate_hook = Arc::clone(&gate_pair);
        let hook: ReconcileTestHook = Arc::new(move || {
            let n = count_hook.fetch_add(1, Ordering::SeqCst);
            if n == 0 {
                let (lock, cvar) = &*gate_hook;
                let mut state = lock.lock().unwrap_or_else(PoisonError::into_inner);
                state.0 = true;
                cvar.notify_all();
                while !state.1 {
                    state = cvar.wait(state).unwrap_or_else(PoisonError::into_inner);
                }
            }
        });

        let watcher = FileWatcher::start_internal(
            folder,
            cache,
            Arc::new(NoopListener),
            IDLE_RECONCILE_INTERVAL,
            Some(hook),
        )
        .expect("start watcher");

        // Trigger the first background reconcile and wait until it enters the hook.
        watcher.request_reconcile();
        {
            let (lock, cvar) = &*gate_pair;
            let mut state = lock.lock().unwrap_or_else(PoisonError::into_inner);
            while !state.0 {
                state = cvar.wait(state).unwrap_or_else(PoisonError::into_inner);
            }
        }

        // Fire 10 concurrent request_reconcile() calls while the first reconcile is in flight.
        std::thread::scope(|scope| {
            for _ in 0..10 {
                scope.spawn(|| {
                    watcher.request_reconcile();
                });
            }
        });

        // Release the in-flight reconcile and allow the coalesced follow-up pass to complete.
        {
            let (lock, cvar) = &*gate_pair;
            let mut state = lock.lock().unwrap_or_else(PoisonError::into_inner);
            state.1 = true;
            cvar.notify_all();
        }

        std::thread::sleep(Duration::from_millis(150));
        watcher.stop();

        // At most 1 in-flight + 1 coalesced follow-up pass.
        assert_eq!(count.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn idle_fallback_skips_when_recently_reconciled_and_runs_after_interval() {
        let sync_temp = TempDir::new().expect("sync temp");
        let cache_temp = TempDir::new().expect("cache temp");
        let folder = SyncFolder::init(sync_temp.path()).expect("init sync");
        let cache = LocalCache::open(&folder, cache_temp.path()).expect("open cache");

        let count = Arc::new(AtomicUsize::new(0));
        let count_hook = Arc::clone(&count);
        let hook: ReconcileTestHook = Arc::new(move || {
            count_hook.fetch_add(1, Ordering::SeqCst);
        });

        let idle_interval = Duration::from_millis(100);
        let watcher = FileWatcher::start_internal(
            folder,
            cache,
            Arc::new(NoopListener),
            idle_interval,
            Some(hook),
        )
        .expect("start watcher");

        // Keep marking reconciles as completed within idle_interval; periodic ticks must skip.
        for _ in 0..4 {
            std::thread::sleep(Duration::from_millis(45));
            watcher.note_reconcile_completed();
        }
        assert_eq!(
            count.load(Ordering::SeqCst),
            0,
            "idle ticks must skip when a reconcile completed within idle_interval"
        );

        // Now let idle_interval elapse without any reconcile; the fallback timer must trigger.
        for _ in 0..20 {
            if count.load(Ordering::SeqCst) >= 1 {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        watcher.stop();
        assert!(
            count.load(Ordering::SeqCst) >= 1,
            "idle fallback must run once idle_interval elapses"
        );
    }

    #[test]
    fn stale_abort_automatically_schedules_single_flight_followup_in_watcher() {
        use std::sync::mpsc;

        use crate::clip::{write_text_history_clip, WriteClipOptions};
        use crate::config::SyncConfig;
        use crate::local_cache::SearchOptions;

        struct ChannelListener(mpsc::Sender<CoreEvent>);
        impl CoreEventListener for ChannelListener {
            fn on_event(&self, event: CoreEvent) {
                let _ = self.0.send(event);
            }
        }

        let sync_temp = TempDir::new().expect("sync temp");
        let cache_temp = TempDir::new().expect("cache temp");
        let folder = SyncFolder::init(sync_temp.path()).expect("init sync");
        let cache = LocalCache::open(&folder, cache_temp.path()).expect("open cache");
        let (event_tx, _event_rx) = mpsc::channel();

        let pass_count = Arc::new(AtomicUsize::new(0));
        let pass_count_hook = Arc::clone(&pass_count);
        let cache_holder: Arc<Mutex<Option<Arc<Mutex<LocalCache>>>>> = Arc::new(Mutex::new(None));
        let cache_holder_hook = Arc::clone(&cache_holder);
        let folder_hook = folder.clone();

        let hook: ReconcileTestHook = Arc::new(move || {
            let pass = pass_count_hook.fetch_add(1, Ordering::SeqCst);
            if pass == 0 {
                // Simulate a concurrent foreground mutation during the unlocked snapshot scan,
                // bumping `mutation_generation` so pass 0 aborts stale and schedules pass 1.
                if let Some(cache_arc) = cache_holder_hook
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .as_ref()
                {
                    let mut guard = cache_arc.lock().unwrap_or_else(PoisonError::into_inner);
                    guard
                        .reconcile(&folder_hook, &SyncConfig::default())
                        .expect("foreground reconcile");
                }
                let abs = folder_hook
                    .root()
                    .join("history/2099-01-01/120000001_dddddddd.txt");
                std::fs::create_dir_all(abs.parent().expect("parent")).expect("mkdir");
                std::fs::write(&abs, "after stale abort").expect("write followup file");
            }
        });

        let watcher = FileWatcher::start_internal(
            folder.clone(),
            cache,
            Arc::new(ChannelListener(event_tx)),
            IDLE_RECONCILE_INTERVAL,
            Some(hook),
        )
        .expect("start watcher");
        *cache_holder.lock().unwrap_or_else(PoisonError::into_inner) = Some(watcher.cache());

        // Write one external file so pass 0 has work to attempt and abort on.
        write_text_history_clip(
            &folder,
            &SyncConfig::default(),
            "initial pending",
            &WriteClipOptions::default(),
        )
        .expect("write initial");
        watcher.request_reconcile();

        for _ in 0..200 {
            let found = {
                let cache_arc = watcher.cache();
                let guard = cache_arc.lock().unwrap_or_else(PoisonError::into_inner);
                guard
                    .search("after stale abort", SearchOptions::default())
                    .expect("search")
            };
            if found.clips.len() == 1 && pass_count.load(Ordering::SeqCst) >= 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }

        watcher.stop();
        assert!(pass_count.load(Ordering::SeqCst) >= 2);
        let cache_arc = watcher.cache();
        let guard = cache_arc.lock().unwrap_or_else(PoisonError::into_inner);
        assert_eq!(
            guard
                .search("after stale abort", SearchOptions::default())
                .expect("search final")
                .clips
                .len(),
            1
        );
    }

    #[test]
    fn watcher_error_event_triggers_compensating_reconcile() {
        let sync_temp = TempDir::new().expect("sync temp");
        let cache_temp = TempDir::new().expect("cache temp");
        let folder = SyncFolder::init(sync_temp.path()).expect("init sync");
        let cache = LocalCache::open(&folder, cache_temp.path()).expect("open cache");

        let count = Arc::new(AtomicUsize::new(0));
        let count_hook = Arc::clone(&count);
        let hook: ReconcileTestHook = Arc::new(move || {
            count_hook.fetch_add(1, Ordering::SeqCst);
        });

        let watcher = FileWatcher::start_internal(
            folder,
            cache,
            Arc::new(NoopListener),
            IDLE_RECONCILE_INTERVAL,
            Some(hook),
        )
        .expect("start watcher");

        assert_eq!(count.load(Ordering::SeqCst), 0);
        watcher.inject_watcher_error(notify::Error::generic("simulated queue overflow"));

        for _ in 0..100 {
            if count.load(Ordering::SeqCst) >= 1 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        watcher.stop();
        assert!(
            count.load(Ordering::SeqCst) >= 1,
            "watcher error must schedule a compensating split reconcile"
        );
    }
}
