//! Integration tests for `History Clip` garbage collection, orphan `Sidecar` cleanup, and empty
//! date directory reclamation.

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use foldclip_core::{
    atomic_write, create_snippet, create_snippet_group, pin_clip, write_image_history_clip,
    write_text_history_clip, ClearHistoryReport, ClipOrigin, ClipWriteOutcome, CoreEvent,
    CoreEventListener, CreateSnippetGroupRequest, CreateSnippetRequest, FileWatcher, GcReport,
    LocalCache, SearchOptions, SearchScope, SidecarOption, SyncConfig, SyncFolder,
    WriteClipOptions, WrittenClip, GC_ADDED_HISTORY_THRESHOLD, GC_INITIAL_DELAY,
};
use tempfile::TempDir;

const BASE_TS_MS: i64 = 1_797_299_580_000;
const MS_PER_DAY: i64 = 86_400_000;
const EVENT_TIMEOUT: Duration = Duration::from_secs(5);

fn setup_env() -> (TempDir, SyncFolder, TempDir, LocalCache, SyncConfig) {
    let sync_temp = TempDir::new().expect("create sync temp dir");
    let cache_temp = TempDir::new().expect("create cache temp dir");
    let folder = SyncFolder::init(sync_temp.path()).expect("init sync folder");
    let cache = LocalCache::open(&folder, cache_temp.path()).expect("open local cache");
    (sync_temp, folder, cache_temp, cache, SyncConfig::default())
}

fn write_clip(
    folder: &SyncFolder,
    config: &SyncConfig,
    text: &str,
    created_at_ms: i64,
    with_sidecar: bool,
) -> WrittenClip {
    let sidecar = if with_sidecar {
        SidecarOption::Enabled(ClipOrigin {
            source_app: Some("com.example.app".to_owned()),
            source_app_name: Some("Example".to_owned()),
            device: Some("Test Mac".to_owned()),
        })
    } else {
        SidecarOption::Disabled
    };
    let options = WriteClipOptions {
        created_at_ms: Some(created_at_ms),
        sidecar,
    };
    match write_text_history_clip(folder, config, text, &options).expect("write history clip") {
        ClipWriteOutcome::Written(clip) => clip,
        ClipWriteOutcome::SkippedPinned { .. } => panic!("unexpected pinned dedup hit"),
    }
}

fn set_limits(config: &mut SyncConfig, max_items: u32, max_age_days: u32) {
    config.history.max_items = max_items;
    config.history.max_age_days = max_age_days;
}

fn snapshot_dir(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn visit(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        if !dir.is_dir() {
            return;
        }
        for entry in fs::read_dir(dir).expect("read dir") {
            let entry = entry.expect("dir entry");
            let path = entry.path();
            let file_type = entry.file_type().expect("entry type");
            if file_type.is_dir() {
                visit(root, &path, out);
            } else if file_type.is_file() {
                let relative = path
                    .strip_prefix(root)
                    .expect("relative path")
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(relative, fs::read(&path).expect("read snapshot file"));
            }
        }
    }
    let mut out = BTreeMap::new();
    visit(dir, dir, &mut out);
    out
}

#[test]
fn gc_enforces_max_items_and_removes_sidecar_cache_row_thumbnail_and_empty_date_dir() {
    let (_sync_temp, folder, cache_temp, mut cache, mut config) = setup_env();
    set_limits(&mut config, 2, 0);

    let old_ts = BASE_TS_MS - 2 * MS_PER_DAY;
    let old = write_clip(&folder, &config, "oldest clip", old_ts, true);
    let middle = write_clip(&folder, &config, "middle clip", BASE_TS_MS, false);
    let newest = write_clip(&folder, &config, "newest clip", BASE_TS_MS + 1000, false);

    let sidecar_rel = old
        .sidecar_relative_path
        .clone()
        .expect("oldest clip has sidecar");
    let old_date_dir = folder
        .history_dir()
        .join(old.relative_path.split('/').nth(1).expect("date segment"));
    assert!(folder.root().join(&old.relative_path).is_file());
    assert!(folder.root().join(&sidecar_rel).is_file());
    assert!(old_date_dir.is_dir());

    cache
        .reconcile(&folder, &config)
        .expect("reconcile before gc");

    let thumbnail_dir = cache_temp.path().join("thumbnails");
    fs::create_dir_all(&thumbnail_dir).expect("create thumbnail dir");
    let old_stem = Path::new(&old.relative_path)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .expect("old file stem");
    let old_hash_thumbnail = thumbnail_dir.join(format!("{}.webp", old.hash));
    let old_stem_thumbnail = thumbnail_dir.join(format!("{old_stem}.webp"));
    let unrelated_thumbnail = thumbnail_dir.join("unrelated.webp");
    fs::write(&old_hash_thumbnail, b"thumb").expect("write hash thumbnail");
    fs::write(&old_stem_thumbnail, b"thumb").expect("write stem thumbnail");
    fs::write(&unrelated_thumbnail, b"keep").expect("write unrelated thumbnail");

    let report = cache
        .run_gc_at(&folder, &config, BASE_TS_MS + 5000)
        .expect("run gc");

    assert_eq!(
        report,
        GcReport {
            clips_removed: 1,
            sidecars_removed: 1,
            conflict_copies_removed: 0,
            thumbnails_removed: 3,
            empty_date_dirs_removed: 1,
        }
    );
    assert!(!folder.root().join(&old.relative_path).exists());
    assert!(!folder.root().join(&sidecar_rel).exists());
    assert!(!old_date_dir.exists());
    assert!(!old_hash_thumbnail.exists());
    assert!(!old_stem_thumbnail.exists());
    assert!(!unrelated_thumbnail.exists());
    assert!(folder.root().join(&middle.relative_path).is_file());
    assert!(folder.root().join(&newest.relative_path).is_file());

    let stats = cache.stats().expect("stats after gc");
    assert_eq!(stats.history_count, 2);

    let reconcile = cache
        .reconcile(&folder, &config)
        .expect("reconcile after gc");
    assert_eq!(reconcile.clips_added, 0);
    assert_eq!(reconcile.clips_removed, 0);
    assert_eq!(reconcile.clips_updated, 0);
    assert_eq!(reconcile.clips_unchanged, 2);
}

#[test]
fn gc_removes_clips_older_than_max_age_days() {
    let (_sync_temp, folder, _cache_temp, mut cache, mut config) = setup_env();
    set_limits(&mut config, 0, 5);

    let now_ms = BASE_TS_MS + 10 * MS_PER_DAY;
    let expired = write_clip(
        &folder,
        &config,
        "expired clip",
        now_ms - 6 * MS_PER_DAY,
        false,
    );
    let boundary = write_clip(
        &folder,
        &config,
        "boundary clip",
        now_ms - 5 * MS_PER_DAY,
        false,
    );
    let recent = write_clip(&folder, &config, "recent clip", now_ms - MS_PER_DAY, false);
    cache
        .reconcile(&folder, &config)
        .expect("reconcile before gc");

    let report = cache.run_gc_at(&folder, &config, now_ms).expect("run gc");

    assert_eq!(report.clips_removed, 1);
    assert!(!folder.root().join(&expired.relative_path).exists());
    assert!(folder.root().join(&boundary.relative_path).is_file());
    assert!(folder.root().join(&recent.relative_path).is_file());
    assert_eq!(cache.stats().expect("stats after gc").history_count, 2);
}

#[test]
fn gc_zero_limits_are_unlimited() {
    let (_sync_temp, folder, _cache_temp, mut cache, mut config) = setup_env();
    set_limits(&mut config, 0, 0);

    let ancient = write_clip(
        &folder,
        &config,
        "ancient clip",
        BASE_TS_MS - 3650 * MS_PER_DAY,
        false,
    );
    let recent = write_clip(&folder, &config, "recent clip", BASE_TS_MS, false);
    cache
        .reconcile(&folder, &config)
        .expect("reconcile before gc");

    let report = cache
        .run_gc_at(&folder, &config, BASE_TS_MS + 3650 * MS_PER_DAY)
        .expect("run gc");

    assert_eq!(report, GcReport::default());
    assert!(folder.root().join(&ancient.relative_path).is_file());
    assert!(folder.root().join(&recent.relative_path).is_file());
    assert_eq!(cache.stats().expect("stats after gc").history_count, 2);
}

#[test]
fn gc_removes_orphan_history_sidecars_and_empty_date_dirs_only() {
    let (_sync_temp, folder, _cache_temp, mut cache, mut config) = setup_env();
    set_limits(&mut config, 0, 0);

    let history = folder.history_dir();
    let empty_date = history.join("2020-01-01");
    let populated_date = history.join("2020-02-02");
    let non_date_dir = history.join("notes");
    let malformed_date = history.join("2020-1-01");
    let invalid_date = history.join("2020-99-99");
    fs::create_dir_all(&empty_date).expect("create empty date dir");
    fs::create_dir_all(&populated_date).expect("create populated date dir");
    fs::create_dir_all(&non_date_dir).expect("create non-date dir");
    fs::create_dir_all(&malformed_date).expect("create malformed date dir");
    fs::create_dir_all(&invalid_date).expect("create invalid date dir");
    let live_clip = populated_date.join("030405000_aaaaaaaa.txt");
    let paired_sidecar = populated_date.join("030405000_aaaaaaaa.meta.toml");
    fs::write(&live_clip, b"live clip").expect("write live clip");
    fs::write(&paired_sidecar, b"schema = 1\n").expect("write paired sidecar");
    let orphan = populated_date.join("030406000_bbbbbbbb.meta.toml");
    fs::write(&orphan, b"schema = 1\n").expect("write orphan sidecar");
    let manual_clip = populated_date.join("live.txt");
    let manual_sidecar = populated_date.join("live.meta.toml");
    fs::write(&manual_clip, b"manual clip").expect("write manual clip");
    fs::write(&manual_sidecar, b"schema = 1\n").expect("write manual sidecar");
    let ghost_sidecar = populated_date.join("ghost.meta.toml");
    fs::write(&ghost_sidecar, b"schema = 1\n").expect("write manual ghost sidecar");
    let invalid_date_orphan = invalid_date.join("030405000_cccccccc.meta.toml");
    fs::write(&invalid_date_orphan, b"schema = 1\n").expect("write invalid date orphan");

    let report = cache
        .run_gc_at(&folder, &config, BASE_TS_MS)
        .expect("run gc");

    assert_eq!(report.clips_removed, 0);
    assert_eq!(report.sidecars_removed, 1);
    assert_eq!(report.empty_date_dirs_removed, 1);
    assert!(report.thumbnails_removed == 0);
    assert!(!empty_date.exists());
    assert!(populated_date.is_dir());
    assert!(live_clip.is_file());
    assert!(paired_sidecar.is_file());
    assert!(!orphan.exists());
    assert!(manual_clip.is_file());
    assert!(manual_sidecar.is_file());
    assert!(ghost_sidecar.is_file());
    assert!(non_date_dir.is_dir());
    assert!(malformed_date.is_dir());
    assert!(invalid_date_orphan.is_file());
    assert!(invalid_date.is_dir());
}

#[test]
fn gc_removes_history_syncthing_conflict_copies_only() {
    let (_sync_temp, folder, _cache_temp, mut cache, mut config) = setup_env();
    set_limits(&mut config, 0, 0);

    let history = folder.history_dir();
    let date_dir = history.join("2020-02-02");
    fs::create_dir_all(&date_dir).expect("create date dir");
    let live_clip = date_dir.join("030405000_aaaaaaaa.txt");
    let live_sidecar = date_dir.join("030405000_aaaaaaaa.meta.toml");
    fs::write(&live_clip, b"live clip").expect("write live clip");
    fs::write(&live_sidecar, b"schema = 1\n").expect("write live sidecar");
    let clip_conflict =
        date_dir.join("030405000_aaaaaaaa.sync-conflict-20261215-010203-ABCDEF.txt");
    let sidecar_conflict =
        date_dir.join("030405000_aaaaaaaa.meta.sync-conflict-20261215-010203-ABCDEF.toml");
    fs::write(&clip_conflict, b"conflicting clip").expect("write clip conflict copy");
    fs::write(&sidecar_conflict, b"schema = 1\n").expect("write sidecar conflict copy");

    // A conflict copy alone in its date dir: removing it also reclaims the directory.
    let conflict_only_dir = history.join("2020-03-03");
    fs::create_dir_all(&conflict_only_dir).expect("create conflict-only date dir");
    let lone_conflict =
        conflict_only_dir.join("030405000_bbbbbbbb.sync-conflict-20261215-010203-ABCDEF.txt");
    fs::write(&lone_conflict, b"lone conflict").expect("write lone conflict copy");

    // Conflict copies outside history/ date directories are not GC's business.
    fs::create_dir_all(folder.pinned_dir()).expect("create pinned dir");
    let pinned_conflict = folder
        .pinned_dir()
        .join("keep.sync-conflict-20261215-010203-ABCDEF.md");
    fs::write(&pinned_conflict, b"pinned conflict").expect("write pinned conflict copy");
    let non_date_dir = history.join("notes");
    fs::create_dir_all(&non_date_dir).expect("create non-date dir");
    let stray_conflict = non_date_dir.join("stray.sync-conflict-20261215-010203-ABCDEF.txt");
    fs::write(&stray_conflict, b"stray conflict").expect("write stray conflict copy");

    let report = cache
        .run_gc_at(&folder, &config, BASE_TS_MS)
        .expect("run gc");

    assert_eq!(
        report,
        GcReport {
            clips_removed: 0,
            sidecars_removed: 0,
            conflict_copies_removed: 3,
            thumbnails_removed: 0,
            empty_date_dirs_removed: 1,
        }
    );
    assert!(live_clip.is_file());
    assert!(live_sidecar.is_file());
    assert!(!clip_conflict.exists());
    assert!(!sidecar_conflict.exists());
    assert!(!conflict_only_dir.exists());
    assert!(pinned_conflict.is_file());
    assert!(stray_conflict.is_file());
}

#[test]
fn gc_preserves_manually_placed_history_files_from_limits() {
    let (_sync_temp, folder, _cache_temp, mut cache, mut config) = setup_env();
    let now_ms = BASE_TS_MS + 10 * MS_PER_DAY;
    set_limits(&mut config, 1, 1);

    let fresh = write_clip(
        &folder,
        &config,
        "fresh standard clip",
        now_ms - 1000,
        false,
    );
    let manual_old_dir = folder.history_dir().join("2020-02-02");
    let manual_new_dir = folder.history_dir().join("2020-02-03");
    fs::create_dir_all(&manual_old_dir).expect("create manual old date dir");
    fs::create_dir_all(&manual_new_dir).expect("create manual new date dir");
    let manual_old = manual_old_dir.join("manual-old.txt");
    let manual_old_sidecar = manual_old_dir.join("manual-old.meta.toml");
    let manual_new = manual_new_dir.join("manual-new.txt");
    let manual_new_sidecar = manual_new_dir.join("manual-new.meta.toml");
    fs::write(&manual_old, b"manual old").expect("write manual old clip");
    fs::write(&manual_old_sidecar, b"schema = 1\n").expect("write manual old sidecar");
    fs::write(&manual_new, b"manual new").expect("write manual new clip");
    fs::write(&manual_new_sidecar, b"schema = 1\n").expect("write manual new sidecar");
    cache
        .reconcile(&folder, &config)
        .expect("reconcile before gc");

    let report = cache.run_gc_at(&folder, &config, now_ms).expect("run gc");

    assert_eq!(report, GcReport::default());
    assert!(folder.root().join(&fresh.relative_path).is_file());
    assert!(manual_old.is_file());
    assert!(manual_old_sidecar.is_file());
    assert!(manual_new.is_file());
    assert!(manual_new_sidecar.is_file());
}

#[test]
fn gc_never_touches_pinned_or_snippets() {
    let (_sync_temp, folder, _cache_temp, mut cache, mut config) = setup_env();
    let now_ms = BASE_TS_MS + 10 * MS_PER_DAY;
    set_limits(&mut config, 1, 1);

    let pinned_source = write_clip(
        &folder,
        &config,
        "pinned clip",
        now_ms - 30 * MS_PER_DAY,
        false,
    );
    let pinned =
        pin_clip(&folder, &config, Path::new(&pinned_source.relative_path)).expect("pin clip");

    let group = create_snippet_group(
        &folder,
        &CreateSnippetGroupRequest {
            name: "Pinned-safe snippets".to_owned(),
            order: Some(1),
            enabled: true,
        },
    )
    .expect("create snippet group");
    let snippet = create_snippet(
        &folder,
        &CreateSnippetRequest::new(&group.id, "Keep me", "body"),
    )
    .expect("create snippet");
    fs::write(
        folder.pinned_dir().join("orphan.meta.toml"),
        b"schema = 1\n",
    )
    .expect("write pinned orphan sidecar");
    fs::create_dir_all(folder.pinned_dir().join("2020-01-01"))
        .expect("create pinned date-like dir");

    let old_history = write_clip(
        &folder,
        &config,
        "old history",
        now_ms - 10 * MS_PER_DAY,
        true,
    );
    let fresh_history = write_clip(&folder, &config, "fresh history", now_ms - 1000, false);
    cache
        .reconcile(&folder, &config)
        .expect("reconcile before gc");

    let pinned_before = snapshot_dir(&folder.pinned_dir());
    let snippets_before = snapshot_dir(&folder.snippets_dir());

    let report = cache.run_gc_at(&folder, &config, now_ms).expect("run gc");

    assert_eq!(report.clips_removed, 1);
    assert!(!folder.root().join(&old_history.relative_path).exists());
    assert!(folder.root().join(&fresh_history.relative_path).is_file());
    assert_eq!(
        snapshot_dir(&folder.pinned_dir()),
        pinned_before,
        "pinned/ must be untouched by gc"
    );
    assert_eq!(
        snapshot_dir(&folder.snippets_dir()),
        snippets_before,
        "snippets/ must be untouched by gc"
    );
    assert!(folder.root().join(&pinned.to_relative_path).is_file());
    assert!(folder.root().join(&snippet.summary.relative_path).is_file());
    let stats = cache.stats().expect("stats after gc");
    assert_eq!(stats.history_count, 1);
    assert_eq!(stats.pinned_count, 1);
    assert_eq!(stats.snippet_count, 1);
}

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
    fn reconcile_cache(&self, config: &SyncConfig) {
        let cache = self.watcher.cache();
        let mut guard = cache.lock().expect("lock watcher cache");
        guard
            .reconcile(&self.folder, config)
            .expect("reconcile watcher cache");
    }

    fn start(config: &SyncConfig) -> Self {
        let sync_temp = TempDir::new().expect("create sync temp dir");
        let cache_temp = TempDir::new().expect("create cache temp dir");
        let folder = SyncFolder::init(sync_temp.path()).expect("init sync folder");
        config.save_to_folder(folder.root()).expect("save config");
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

    fn next_matching(&self, mut predicate: impl FnMut(&CoreEvent) -> bool) -> CoreEvent {
        let deadline = Instant::now() + EVENT_TIMEOUT;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(!remaining.is_zero(), "timed out waiting for matching event");
            let event = self.events.recv_timeout(remaining).expect("expected event");
            if predicate(&event) {
                return event;
            }
        }
    }
}

fn history_file_count(folder: &SyncFolder) -> usize {
    snapshot_dir(&folder.history_dir()).len()
}

#[test]
fn watcher_manual_gc_removes_over_limit_clips_and_emits_history_event() {
    let mut config = SyncConfig::default();
    set_limits(&mut config, 2, 0);
    let env = WatcherEnv::start(&config);

    let first = write_clip(&env.folder, &config, "clip one", BASE_TS_MS, false);
    let second = write_clip(&env.folder, &config, "clip two", BASE_TS_MS + 1000, false);
    let third = write_clip(&env.folder, &config, "clip three", BASE_TS_MS + 2000, false);
    env.reconcile_cache(&config);

    let report = env.watcher.run_gc().expect("manual watcher gc");
    assert_eq!(report.clips_removed, 1);
    assert!(!env.folder.root().join(&first.relative_path).exists());
    assert!(env.folder.root().join(&second.relative_path).is_file());
    assert!(env.folder.root().join(&third.relative_path).is_file());

    let event = env.next_matching(|event| {
        matches!(
            event,
            CoreEvent::HistoryChanged {
                added: 0,
                updated: 0,
                removed: 1
            }
        )
    });
    assert_eq!(
        event,
        CoreEvent::HistoryChanged {
            added: 0,
            updated: 0,
            removed: 1
        }
    );
}

#[test]
fn watcher_gc_runs_after_cumulative_threshold_of_added_history_clips() {
    let mut config = SyncConfig::default();
    let max_items = GC_ADDED_HISTORY_THRESHOLD - 1;
    set_limits(
        &mut config,
        u32::try_from(max_items).expect("threshold fits u32"),
        0,
    );
    let env = WatcherEnv::start(&config);

    for index in 0..GC_ADDED_HISTORY_THRESHOLD as i64 {
        let _ = write_clip(
            &env.folder,
            &config,
            &format!("threshold clip {index}"),
            BASE_TS_MS + index,
            false,
        );
    }

    env.next_matching(|event| {
        matches!(
            event,
            CoreEvent::HistoryChanged {
                added: _,
                updated: _,
                removed
            } if *removed > 0
        )
    });

    assert_eq!(
        history_file_count(&env.folder),
        max_items,
        "gc should retain max_items after threshold trigger"
    );
}

#[test]
fn watcher_gc_counts_history_clips_recorded_as_self_writes() {
    let mut config = SyncConfig::default();
    let max_items = GC_ADDED_HISTORY_THRESHOLD - 1;
    set_limits(
        &mut config,
        u32::try_from(max_items).expect("threshold fits u32"),
        0,
    );
    let env = WatcherEnv::start(&config);

    for index in 0..GC_ADDED_HISTORY_THRESHOLD as i64 {
        let clip = write_clip(
            &env.folder,
            &config,
            &format!("self-write clip {index}"),
            BASE_TS_MS + index,
            false,
        );
        env.reconcile_cache(&config);
        env.watcher
            .record_self_write(&clip.relative_path)
            .expect("record self write");
    }

    env.next_matching(|event| {
        matches!(
            event,
            CoreEvent::HistoryChanged { removed, .. } if *removed > 0
        )
    });

    assert_eq!(
        history_file_count(&env.folder),
        max_items,
        "gc should retain max_items after self-write threshold trigger"
    );
}

#[test]
fn watcher_gc_runs_after_initial_delay() {
    let mut config = SyncConfig::default();
    set_limits(&mut config, 2, 0);

    let sync_temp = TempDir::new().expect("create sync temp dir");
    let cache_temp = TempDir::new().expect("create cache temp dir");
    let folder = SyncFolder::init(sync_temp.path()).expect("init sync folder");
    config.save_to_folder(folder.root()).expect("save config");
    let first = write_clip(&folder, &config, "startup clip one", BASE_TS_MS, false);
    let _second = write_clip(
        &folder,
        &config,
        "startup clip two",
        BASE_TS_MS + 1000,
        false,
    );
    let _third = write_clip(
        &folder,
        &config,
        "startup clip three",
        BASE_TS_MS + 2000,
        false,
    );
    let cache = LocalCache::open(&folder, cache_temp.path()).expect("open local cache");
    let (tx, rx) = mpsc::channel();
    let listener = Arc::new(RecordingListener { tx });

    let started = Instant::now();
    let watcher = FileWatcher::start(folder.clone(), cache, listener).expect("start file watcher");
    assert_eq!(history_file_count(&folder), 3);

    let deadline = started + GC_INITIAL_DELAY + EVENT_TIMEOUT;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(!remaining.is_zero(), "timed out waiting for startup gc");
        if let CoreEvent::HistoryChanged { removed, .. } = rx
            .recv_timeout(remaining)
            .expect("expected startup gc event")
        {
            if removed > 0 {
                break;
            }
        }
    }
    let elapsed = started.elapsed();
    assert!(
        elapsed >= GC_INITIAL_DELAY.saturating_sub(Duration::from_secs(1)),
        "startup gc ran too early: {elapsed:?}"
    );
    assert_eq!(history_file_count(&folder), 2);
    assert!(!folder.root().join(&first.relative_path).exists());
    drop(watcher);
}

#[test]
fn clear_history_removes_all_history_preserves_pinned_snippets_and_config_and_updates_cache() {
    let (_sync_temp, folder, cache_temp, mut cache, config) = setup_env();
    config.save_to_folder(folder.root()).expect("save config");
    atomic_write(&folder.root().join(".stignore"), b".DS_Store\n").expect("write stignore");

    let h1 = write_clip(&folder, &config, "history alpha", BASE_TS_MS, true);
    let h2 = write_clip(
        &folder,
        &config,
        "history beta",
        BASE_TS_MS - 2 * MS_PER_DAY,
        false,
    );

    // Manual history file + orphan sidecar.
    let manual_rel = "history/2026-12-10/manual_note.md";
    atomic_write(&folder.root().join(manual_rel), b"manual history content")
        .expect("write manual history");
    let orphan_sidecar_rel = "history/2026-12-10/235959000_deadbeef.meta.toml";
    atomic_write(
        &folder.root().join(orphan_sidecar_rel),
        b"schema = 1\ncreated_at_ms = 1700000000000\n",
    )
    .expect("write orphan sidecar");

    // Syncthing conflict copies: two beside real clips, one alone in its own date dir.
    for conflict_rel in [
        "history/2026-12-10/235959000_deadbeef.sync-conflict-20261215-010203-ABCDEF.txt",
        "history/2026-12-10/235959000_deadbeef.meta.sync-conflict-20261215-010203-ABCDEF.toml",
        "history/2020-03-03/030405000_aaaaaaaa.sync-conflict-20261215-010203-ABCDEF.md",
    ] {
        atomic_write(&folder.root().join(conflict_rel), b"conflict copy")
            .expect("write conflict copy");
    }

    // Unique history image + shared image whose hash is also in pinned/.
    let unique_img = common::sample_png_bytes(16, 16);
    let shared_img = common::sample_png_bytes(32, 24);
    let ClipWriteOutcome::Written(unique_img_written) = write_image_history_clip(
        &folder,
        &config,
        &unique_img,
        &WriteClipOptions {
            created_at_ms: Some(BASE_TS_MS + 1000),
            sidecar: SidecarOption::Disabled,
        },
    )
    .expect("write unique image") else {
        panic!("expected unique image written");
    };
    let ClipWriteOutcome::Written(shared_img_written) = write_image_history_clip(
        &folder,
        &config,
        &shared_img,
        &WriteClipOptions {
            created_at_ms: Some(BASE_TS_MS + 2000),
            sidecar: SidecarOption::Disabled,
        },
    )
    .expect("write shared image") else {
        panic!("expected shared image written");
    };
    let pinned_shared = pin_clip(
        &folder,
        &config,
        Path::new(&shared_img_written.relative_path),
    )
    .expect("pin shared image");

    // Also keep a pinned text clip and a snippet.
    let pinned_text_src = write_clip(&folder, &config, "pinned keepsake", BASE_TS_MS + 3000, true);
    let pinned_text =
        pin_clip(&folder, &config, Path::new(&pinned_text_src.relative_path)).expect("pin text");

    let group = create_snippet_group(
        &folder,
        &CreateSnippetGroupRequest {
            name: "Work".to_owned(),
            order: Some(1),
            enabled: true,
        },
    )
    .expect("create snippet group");
    create_snippet(
        &folder,
        &CreateSnippetRequest {
            group_id: group.id,
            title: "Greeting".to_owned(),
            body: "Hello from snippet".to_owned(),
            order: Some(1),
            enabled: true,
        },
    )
    .expect("create snippet");

    cache.reconcile(&folder, &config).expect("reconcile");
    let thumbnail_dir = cache_temp.path().join("thumbnails");
    fs::create_dir_all(&thumbnail_dir).expect("create thumbnail dir");
    let unique_thumb = thumbnail_dir.join(format!("{}.webp", unique_img_written.hash));
    let shared_thumb = thumbnail_dir.join(format!("{}.webp", pinned_shared.hash));
    fs::write(&unique_thumb, b"unique").expect("write unique thumb");
    fs::write(&shared_thumb, b"shared").expect("write shared thumb");

    let pinned_before = snapshot_dir(&folder.pinned_dir());
    let snippets_before = snapshot_dir(&folder.snippets_dir());
    let config_before = fs::read(folder.root().join("config.toml")).expect("read config");
    let gitignore_before = fs::read(folder.root().join(".gitignore")).expect("read gitignore");
    let stignore_before = fs::read(folder.root().join(".stignore")).expect("read stignore");

    let report = cache.clear_history(&folder).expect("clear history");
    assert_eq!(
        report,
        ClearHistoryReport {
            clips_removed: 4,    // h1, h2, manual_note.md, unique_img
            sidecars_removed: 2, // h1 sidecar + orphan sidecar
            conflict_copies_removed: 3,
            thumbnails_removed: 1, // unique_thumb removed; shared_thumb preserved
            empty_date_dirs_removed: 4, // + 2020-03-03, emptied by conflict removal
        }
    );

    assert!(folder.history_dir().is_dir(), "history root preserved");
    assert!(!folder.root().join(&h1.relative_path).exists());
    assert!(!folder.root().join(&h2.relative_path).exists());
    assert!(!folder.root().join(manual_rel).exists());
    assert!(!folder.root().join(orphan_sidecar_rel).exists());
    assert!(!folder
        .root()
        .join(&unique_img_written.relative_path)
        .exists());
    assert!(!unique_thumb.exists());
    assert!(shared_thumb.is_file());

    assert_eq!(snapshot_dir(&folder.pinned_dir()), pinned_before);
    assert_eq!(snapshot_dir(&folder.snippets_dir()), snippets_before);
    assert_eq!(
        fs::read(folder.root().join("config.toml")).expect("read config after"),
        config_before
    );
    assert_eq!(
        fs::read(folder.root().join(".gitignore")).expect("read gitignore after"),
        gitignore_before
    );
    assert_eq!(
        fs::read(folder.root().join(".stignore")).expect("read stignore after"),
        stignore_before
    );

    let overview = cache
        .query_history_overview(&config.display)
        .expect("overview after clear");
    assert_eq!(overview.total_history_count, 0);
    assert!(overview.visible_history.is_empty());
    assert_eq!(overview.pinned.len(), 2);
    assert!(overview
        .pinned
        .iter()
        .any(|clip| clip.relative_path == pinned_text.to_relative_path));

    let search_history = cache
        .search(
            "history alpha",
            SearchOptions {
                scope: SearchScope::ClipsAndSnippets,
                limit: 10,
            },
        )
        .expect("search deleted history");
    assert!(search_history.clips.is_empty());

    let search_pinned = cache
        .search(
            "pinned keepsake",
            SearchOptions {
                scope: SearchScope::ClipsOnly,
                limit: 10,
            },
        )
        .expect("search pinned");
    assert_eq!(search_pinned.clips.len(), 1);

    // Clearing an already-empty history is idempotent and preserves ignored dotfiles.
    atomic_write(&folder.history_dir().join(".DS_Store"), b"keep").expect("write dotfile");
    let second_report = cache.clear_history(&folder).expect("second clear");
    assert_eq!(second_report, ClearHistoryReport::default());
    assert!(folder.history_dir().join(".DS_Store").is_file());
}

#[test]
fn gc_5000_clips_selects_from_index_without_reading_kept_files() {
    use foldclip_core::history_relative_path;

    let (_sync_temp, folder, _cache_temp, mut cache, mut config) = setup_env();
    let total_clips = 5_000usize;
    let keep_items = 4_900u32;
    set_limits(&mut config, keep_items, 0);

    let mut newest_path = String::new();
    for i in 0..total_clips {
        let ts = BASE_TS_MS + i64::try_from(i).expect("index fits i64") * 10;
        let body = format!("gc-5k-clip-{i:04}");
        let hash = foldclip_core::blake3_hex(body.as_bytes());
        let rel = history_relative_path(ts, &hash, "txt").expect("history rel path");
        let abs = folder.root().join(&rel);
        fs::create_dir_all(abs.parent().expect("date dir")).expect("create date dir");
        fs::write(&abs, body.as_bytes()).expect("write clip");
        if i + 1 == total_clips {
            newest_path = rel.to_string_lossy().replace('\\', "/");
        }
    }

    cache
        .reconcile(&folder, &config)
        .expect("reconcile 5000 clips");
    assert_eq!(cache.stats().expect("stats before gc").history_count, 5_000);

    // Corrupt a kept clip's bytes on disk after indexing: index-based GC must never read kept
    // file payloads, so GC must still succeed and leave this kept file untouched.
    fs::write(folder.root().join(&newest_path), [0xFF, 0xFE, 0x00]).expect("corrupt kept file");

    let started = Instant::now();
    let report = cache
        .run_gc_at(&folder, &config, BASE_TS_MS + 100_000)
        .expect("gc 5000 clips");
    let elapsed = started.elapsed();
    eprintln!(
        "gc_5000_clips_elapsed_ms={:.2}",
        elapsed.as_secs_f64() * 1000.0
    );

    assert_eq!(report.clips_removed, 100);
    assert!(folder.root().join(&newest_path).is_file());
    assert_eq!(cache.stats().expect("stats after gc").history_count, 4_900);
}

#[test]
fn watcher_gc_deletion_registers_self_write_guard_and_avoids_redundant_reconcile() {
    let mut config = SyncConfig::default();
    set_limits(&mut config, 1, 0);
    let env = WatcherEnv::start(&config);

    let first = write_clip(&env.folder, &config, "gc self guard one", BASE_TS_MS, true);
    let second = write_clip(
        &env.folder,
        &config,
        "gc self guard two",
        BASE_TS_MS + 1000,
        false,
    );
    env.reconcile_cache(&config);
    while env.events.try_recv().is_ok() {}

    let report = env.watcher.run_gc().expect("watcher run gc");
    assert_eq!(report.clips_removed, 1);
    assert_eq!(report.sidecars_removed, 1);
    assert!(!env.folder.root().join(&first.relative_path).exists());
    assert!(env.folder.root().join(&second.relative_path).is_file());

    let gc_event = env.next_matching(|event| {
        matches!(
            event,
            CoreEvent::HistoryChanged {
                added: 0,
                updated: 0,
                removed: 1
            }
        )
    });
    assert_eq!(
        gc_event,
        CoreEvent::HistoryChanged {
            added: 0,
            updated: 0,
            removed: 1
        }
    );

    // Wait beyond WATCH_DEBOUNCE (300 ms); SelfWriteGuard must suppress any follow-up reconcile.
    std::thread::sleep(Duration::from_millis(500));
    let trailing: Vec<CoreEvent> = env.events.try_iter().collect();
    assert!(
        trailing.is_empty(),
        "expected no redundant watcher events after GC deletion, got {trailing:?}"
    );
}
