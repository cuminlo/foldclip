//! Integration tests for the debounced `Sync Folder` file watcher, `SelfWriteGuard`, and
//! `CoreEventListener` event dispatch.

use std::fs;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use foldclip_core::{
    atomic_write, pin_clip, write_text_history_clip, ClipKind, ClipWriteOutcome, CoreEvent,
    CoreEventListener, FileWatcher, LocalCache, SidecarOption, SyncConfig, SyncFolder,
    WriteClipOptions,
};
use tempfile::TempDir;

const BASE_TS_MS: i64 = 1_797_299_580_000;
const EVENT_TIMEOUT: Duration = Duration::from_secs(5);

struct RecordingListener {
    tx: mpsc::Sender<CoreEvent>,
}

impl CoreEventListener for RecordingListener {
    fn on_event(&self, event: CoreEvent) {
        let _ = self.tx.send(event);
    }
}

struct WatcherEnv {
    _sync_temp: TempDir,
    _cache_temp: TempDir,
    folder: SyncFolder,
    watcher: FileWatcher,
    events: Receiver<CoreEvent>,
}

impl WatcherEnv {
    fn start() -> Self {
        let sync_temp = TempDir::new().expect("create sync temp dir");
        let cache_temp = TempDir::new().expect("create cache temp dir");
        let folder = SyncFolder::init(sync_temp.path()).expect("init sync folder");
        let cache = LocalCache::open(&folder, cache_temp.path()).expect("open local cache");
        let (tx, rx) = mpsc::channel();
        let listener = Arc::new(RecordingListener { tx });
        let watcher =
            FileWatcher::start(folder.clone(), cache, listener).expect("start file watcher");
        Self {
            _sync_temp: sync_temp,
            _cache_temp: cache_temp,
            folder,
            watcher,
            events: rx,
        }
    }

    fn next_event(&self, timeout: Duration) -> CoreEvent {
        self.events
            .recv_timeout(timeout)
            .expect("expected core event before timeout")
    }

    fn assert_no_event(&self, wait: Duration) {
        match self.events.recv_timeout(wait) {
            Err(RecvTimeoutError::Timeout) => {}
            Ok(event) => panic!("unexpected event: {event:?}"),
            Err(RecvTimeoutError::Disconnected) => panic!("listener channel disconnected"),
        }
    }

    fn reconcile_cache(&self) {
        let cache = self.watcher.cache();
        let mut cache = cache.lock().expect("lock local cache");
        cache
            .reconcile(&self.folder, &SyncConfig::default())
            .expect("reconcile local cache");
    }
}

fn assert_no_conflict_event(env: &WatcherEnv, wait: Duration) {
    let deadline = Instant::now() + wait;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match env.events.recv_timeout(remaining) {
            Err(RecvTimeoutError::Timeout) => break,
            Err(RecvTimeoutError::Disconnected) => panic!("listener channel disconnected"),
            Ok(CoreEvent::ConflictDetected { .. }) => {
                panic!("unexpected conflict event")
            }
            Ok(_) => {}
        }
    }
}

fn write_history_clip(folder: &SyncFolder, text: &str, created_at_ms: i64) -> String {
    let options = WriteClipOptions {
        created_at_ms: Some(created_at_ms),
        sidecar: SidecarOption::Disabled,
    };
    match write_text_history_clip(folder, &SyncConfig::default(), text, &options)
        .expect("write history clip")
    {
        ClipWriteOutcome::Written(written) => written.relative_path,
        ClipWriteOutcome::SkippedPinned { .. } => panic!("unexpected pinned dedup hit"),
    }
}

fn next_matching(env: &WatcherEnv, mut predicate: impl FnMut(&CoreEvent) -> bool) -> CoreEvent {
    let deadline = Instant::now() + EVENT_TIMEOUT;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let event = env.events.recv_timeout(remaining).expect("expected event");
        if predicate(&event) {
            return event;
        }
    }
}

fn assert_text_candidate(event: CoreEvent, relative_path: &str, created_at_ms: i64) {
    assert_eq!(
        event,
        CoreEvent::SyncAutoCopyCandidate {
            relative_path: relative_path.to_owned(),
            created_at_ms,
            kind: ClipKind::Text,
        }
    );
}

#[test]
fn watcher_debounces_bursts_with_sliding_window() {
    let env = WatcherEnv::start();

    let _first = write_history_clip(&env.folder, "first clip", BASE_TS_MS);
    std::thread::sleep(Duration::from_millis(80));
    let _second = write_history_clip(&env.folder, "second clip", BASE_TS_MS + 1000);
    std::thread::sleep(Duration::from_millis(80));
    let third_path = write_history_clip(&env.folder, "third clip", BASE_TS_MS + 2000);

    assert_eq!(
        env.next_event(EVENT_TIMEOUT),
        CoreEvent::HistoryChanged {
            added: 3,
            updated: 0,
            removed: 0,
        }
    );
    assert_text_candidate(
        env.next_event(EVENT_TIMEOUT),
        &third_path,
        BASE_TS_MS + 2000,
    );
    env.assert_no_event(Duration::from_millis(500));
}

#[test]
fn watcher_emits_history_add_modify_and_delete_events() {
    let env = WatcherEnv::start();

    let relative_path = write_history_clip(&env.folder, "external add", BASE_TS_MS);
    assert_eq!(
        env.next_event(EVENT_TIMEOUT),
        CoreEvent::HistoryChanged {
            added: 1,
            updated: 0,
            removed: 0,
        }
    );
    assert_text_candidate(env.next_event(EVENT_TIMEOUT), &relative_path, BASE_TS_MS);

    atomic_write(
        &env.folder.root().join(&relative_path),
        b"external modification with more bytes",
    )
    .expect("modify clip");
    assert_eq!(
        env.next_event(EVENT_TIMEOUT),
        CoreEvent::HistoryChanged {
            added: 0,
            updated: 1,
            removed: 0,
        }
    );
    env.assert_no_event(Duration::from_millis(200));

    fs::remove_file(env.folder.root().join(&relative_path)).expect("delete clip");
    assert_eq!(
        env.next_event(EVENT_TIMEOUT),
        CoreEvent::HistoryChanged {
            added: 0,
            updated: 0,
            removed: 1,
        }
    );
    env.assert_no_event(Duration::from_millis(200));
}

#[test]
fn watcher_emits_pinned_and_snippets_events() {
    let env = WatcherEnv::start();

    let relative_path = write_history_clip(&env.folder, "pin me", BASE_TS_MS);
    assert_eq!(
        env.next_event(EVENT_TIMEOUT),
        CoreEvent::HistoryChanged {
            added: 1,
            updated: 0,
            removed: 0,
        }
    );
    assert_text_candidate(env.next_event(EVENT_TIMEOUT), &relative_path, BASE_TS_MS);

    let moved = pin_clip(
        &env.folder,
        &SyncConfig::default(),
        Path::new(&relative_path),
    )
    .expect("pin clip");
    assert_eq!(
        env.next_event(EVENT_TIMEOUT),
        CoreEvent::HistoryChanged {
            added: 0,
            updated: 0,
            removed: 1,
        }
    );
    assert_eq!(
        env.next_event(EVENT_TIMEOUT),
        CoreEvent::PinnedChanged {
            added: 1,
            updated: 0,
            removed: 0,
        }
    );

    atomic_write(
        &env.folder.root().join("snippets/01_work/note.md"),
        b"# Note\n\nsnippet body",
    )
    .expect("create snippet");
    assert_eq!(
        env.next_event(EVENT_TIMEOUT),
        CoreEvent::SnippetsChanged {
            added: 1,
            updated: 0,
            removed: 0,
        }
    );

    fs::remove_file(env.folder.root().join(&moved.to_relative_path)).expect("delete pinned clip");
    assert_eq!(
        env.next_event(EVENT_TIMEOUT),
        CoreEvent::PinnedChanged {
            added: 0,
            updated: 0,
            removed: 1,
        }
    );
}

#[test]
fn watcher_self_write_guard_suppresses_engine_writes_until_external_change() {
    let env = WatcherEnv::start();

    let relative_path = write_history_clip(&env.folder, "external seed", BASE_TS_MS);
    assert_eq!(
        env.next_event(EVENT_TIMEOUT),
        CoreEvent::HistoryChanged {
            added: 1,
            updated: 0,
            removed: 0,
        }
    );
    assert_text_candidate(env.next_event(EVENT_TIMEOUT), &relative_path, BASE_TS_MS);

    atomic_write(
        &env.folder.root().join(&relative_path),
        b"engine self write",
    )
    .expect("engine self write");
    env.reconcile_cache();
    env.watcher
        .record_self_write(&relative_path)
        .expect("record self write hash");
    env.assert_no_event(Duration::from_millis(650));

    atomic_write(
        &env.folder.root().join(&relative_path),
        b"external overwrite",
    )
    .expect("external overwrite");
    assert_eq!(
        env.next_event(EVENT_TIMEOUT),
        CoreEvent::HistoryChanged {
            added: 0,
            updated: 1,
            removed: 0,
        }
    );
    env.assert_no_event(Duration::from_millis(200));
}

#[test]
fn watcher_emits_conflict_events_for_snippets_conflict_copies() {
    let env = WatcherEnv::start();

    let conflict_rel = "snippets/01_work/note.sync-conflict-20261215-120000-ABCDE.md";
    atomic_write(&env.folder.root().join(conflict_rel), b"conflict body")
        .expect("write conflict snippet");
    let conflict = next_matching(&env, |event| {
        matches!(event, CoreEvent::ConflictDetected { .. })
    });
    match conflict {
        CoreEvent::ConflictDetected {
            relative_path,
            message,
        } => {
            assert_eq!(relative_path, conflict_rel);
            assert!(!message.is_empty());
        }
        other => panic!("unexpected event: {other:?}"),
    }

    let meta_conflict_rel = "snippets/01_work/_folder.sync-conflict-20261215-120000-ABCDE.toml";
    atomic_write(&env.folder.root().join(meta_conflict_rel), b"schema = 1\n")
        .expect("write conflict folder metadata");
    let meta_conflict = next_matching(&env, |event| {
        matches!(event, CoreEvent::ConflictDetected { .. })
    });
    match meta_conflict {
        CoreEvent::ConflictDetected {
            relative_path,
            message,
        } => {
            assert_eq!(relative_path, meta_conflict_rel);
            assert!(!message.is_empty());
        }
        other => panic!("unexpected event: {other:?}"),
    }

    atomic_write(
        &env.folder.root().join("snippets/01_work/other.md"),
        b"# Other\n\nsnippet body",
    )
    .expect("create unrelated snippet");
    assert_eq!(
        env.next_event(EVENT_TIMEOUT),
        CoreEvent::SnippetsChanged {
            added: 1,
            updated: 0,
            removed: 0,
        }
    );
    assert_no_conflict_event(&env, Duration::from_millis(450));

    fs::remove_file(env.folder.root().join(meta_conflict_rel))
        .expect("delete conflict folder metadata");
    assert_no_conflict_event(&env, Duration::from_millis(650));
}

#[test]
fn watcher_filters_ignored_and_out_of_zone_paths() {
    let env = WatcherEnv::start();

    atomic_write(&env.folder.root().join("history/.hidden.txt"), b"hidden")
        .expect("write hidden file");
    atomic_write(
        &env.folder.root().join("history/.foldclip-tmp-ignored"),
        b"temp",
    )
    .expect("write temp file");
    atomic_write(&env.folder.root().join("Thumbs.db"), b"thumbs").expect("write Thumbs.db");
    atomic_write(
        &env.folder
            .root()
            .join("history/sample.sync-conflict-20261215-120000-ABCDE.md"),
        b"conflict in history",
    )
    .expect("write history conflict copy");
    atomic_write(&env.folder.root().join("notes.md"), b"outside zones")
        .expect("write out-of-zone file");

    env.assert_no_event(Duration::from_millis(600));
}

#[test]
fn watcher_emits_config_warning_on_startup_and_config_change() {
    let sync_temp = TempDir::new().expect("create sync temp dir");
    let cache_temp = TempDir::new().expect("create cache temp dir");
    let folder = SyncFolder::init(sync_temp.path()).expect("init sync folder");
    fs::write(folder.config_path(), "not valid = [ toml").expect("write broken config");
    let cache = LocalCache::open(&folder, cache_temp.path()).expect("open local cache");
    let (tx, rx) = mpsc::channel();
    let listener = Arc::new(RecordingListener { tx });
    let _watcher = FileWatcher::start(folder.clone(), cache, listener).expect("start watcher");

    let startup = rx
        .recv_timeout(Duration::from_millis(500))
        .expect("startup warning");
    assert!(matches!(startup, CoreEvent::ConfigWarning { .. }));

    atomic_write(&folder.config_path(), b"schema = [broken").expect("rewrite broken config");
    let changed = rx
        .recv_timeout(EVENT_TIMEOUT)
        .expect("config change warning");
    assert!(matches!(changed, CoreEvent::ConfigWarning { .. }));
}

#[test]
fn watcher_request_reconcile_returns_immediately_and_indexes_changes() {
    let env = WatcherEnv::start();
    let clip = write_history_clip(&env.folder, "requested background clip", BASE_TS_MS);

    let start = Instant::now();
    env.watcher.request_reconcile();
    assert!(start.elapsed() < Duration::from_millis(50));

    let event = next_matching(&env, |event| {
        matches!(event, CoreEvent::HistoryChanged { .. })
    });
    assert_eq!(
        event,
        CoreEvent::HistoryChanged {
            added: 1,
            updated: 0,
            removed: 0,
        }
    );
    assert_text_candidate(env.next_event(EVENT_TIMEOUT), &clip, BASE_TS_MS);
}

#[test]
fn watcher_startup_baseline_and_cache_rebuild_emit_no_candidate() {
    let sync_temp = TempDir::new().expect("create sync temp dir");
    let cache_temp = TempDir::new().expect("create cache temp dir");
    let folder = SyncFolder::init(sync_temp.path()).expect("init sync folder");
    let existing_path = write_history_clip(&folder, "already synced", BASE_TS_MS);

    let (tx, rx) = mpsc::channel();
    let listener = Arc::new(RecordingListener { tx });
    let cache = LocalCache::open(&folder, cache_temp.path()).expect("open local cache");
    let _watcher =
        FileWatcher::start(folder.clone(), cache, listener.clone()).expect("start watcher");
    let mut baseline_events = Vec::new();
    let deadline = Instant::now() + Duration::from_millis(500);
    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(remaining) {
            Ok(event) => baseline_events.push(event),
            Err(RecvTimeoutError::Timeout) => break,
            Err(RecvTimeoutError::Disconnected) => panic!("listener channel disconnected"),
        }
    }
    assert!(
        !baseline_events
            .iter()
            .any(|event| matches!(event, CoreEvent::SyncAutoCopyCandidate { .. })),
        "startup baseline must not emit a candidate: {baseline_events:?}"
    );
    assert!(baseline_events
        .iter()
        .any(|event| matches!(event, CoreEvent::HistoryChanged { added: 1, .. })));

    // A Local Cache rebuild opens a fresh cache over the same Sync Folder; its first baseline
    // Reconcile must also stay silent.
    let rebuilt_cache_temp = TempDir::new().expect("create rebuilt cache temp dir");
    let rebuilt_cache =
        LocalCache::open(&folder, rebuilt_cache_temp.path()).expect("open rebuilt local cache");
    let (tx2, rx2) = mpsc::channel();
    let listener2 = Arc::new(RecordingListener { tx: tx2 });
    let _rebuilt_watcher = FileWatcher::start(folder.clone(), rebuilt_cache, listener2)
        .expect("start rebuilt watcher");
    let rebuilt_event = rx2.recv_timeout(EVENT_TIMEOUT).expect("baseline event");
    assert!(matches!(
        rebuilt_event,
        CoreEvent::HistoryChanged { added: 1, .. }
    ));
    assert!(
        matches!(
            rx2.recv_timeout(Duration::from_millis(400)),
            Err(RecvTimeoutError::Timeout)
        ),
        "cache rebuild baseline must not emit a candidate for {existing_path}"
    );
}

#[test]
fn watcher_skips_candidate_for_older_backfill_after_newer_history_exists() {
    let env = WatcherEnv::start();
    let newer_path = write_history_clip(&env.folder, "newer synced clip", BASE_TS_MS + 5000);
    assert_eq!(
        env.next_event(EVENT_TIMEOUT),
        CoreEvent::HistoryChanged {
            added: 1,
            updated: 0,
            removed: 0,
        }
    );
    assert_text_candidate(
        env.next_event(EVENT_TIMEOUT),
        &newer_path,
        BASE_TS_MS + 5000,
    );

    let _older_path = write_history_clip(&env.folder, "older backfill", BASE_TS_MS + 1000);
    assert_eq!(
        env.next_event(EVENT_TIMEOUT),
        CoreEvent::HistoryChanged {
            added: 1,
            updated: 0,
            removed: 0,
        }
    );
    env.assert_no_event(Duration::from_millis(500));
}

#[test]
fn watcher_skips_candidate_when_latest_history_is_a_local_file_clip() {
    let env = WatcherEnv::start();
    let cache_handle = env.watcher.cache();
    let mut cache = cache_handle.lock().expect("lock local cache");
    cache
        .write_file_clip(
            &["/tmp/foldclip-sync-auto-copy-test.txt".to_owned()],
            &WriteClipOptions {
                created_at_ms: Some(BASE_TS_MS + 10_000),
                sidecar: SidecarOption::Disabled,
            },
        )
        .expect("write local file clip");
    drop(cache);

    let _external_path = write_history_clip(&env.folder, "older external clip", BASE_TS_MS + 1000);
    assert_eq!(
        env.next_event(EVENT_TIMEOUT),
        CoreEvent::HistoryChanged {
            added: 1,
            updated: 0,
            removed: 0,
        }
    );
    env.assert_no_event(Duration::from_millis(500));
}
