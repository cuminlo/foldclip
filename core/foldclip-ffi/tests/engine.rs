//! Integration tests driving the UniFFI `CoreEngine` exactly as the native clients do.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use foldclip_core::{atomic_write, blake3_hex, history_relative_path, SyncFolder};
use foldclip_ffi::{
    ClipOrigin, ClipWriteOutcome, ClipZone, CoreEngine, CoreError, CoreEvent, CoreEventListener,
    CreateSnippetGroupRequest, CreateSnippetRequest, OrderUpdate, SearchScope, SidecarOption,
    UpdateSnippetGroupRequest, UpdateSnippetRequest, WriteClipOptions,
};
use tempfile::TempDir;

/// Base fixture timestamp (2023-11-14T22:13:20Z); fixtures step by one second.
const BASE_MS: i64 = 1_700_000_000_000;

#[derive(Default)]
struct RecordingListener {
    events: Mutex<Vec<CoreEvent>>,
}

impl RecordingListener {
    fn take(&self) -> Vec<CoreEvent> {
        std::mem::take(&mut *self.events.lock().expect("listener events mutex"))
    }
}

impl CoreEventListener for RecordingListener {
    fn on_event(&self, event: CoreEvent) -> Result<(), CoreError> {
        self.events
            .lock()
            .expect("listener events mutex")
            .push(event);
        Ok(())
    }
}

struct Harness {
    _sync: TempDir,
    _cache: TempDir,
    folder: SyncFolder,
    listener: Arc<RecordingListener>,
    engine: Arc<CoreEngine>,
}

fn open_engine() -> Harness {
    let sync = TempDir::new().expect("sync temp dir");
    let cache = TempDir::new().expect("cache temp dir");
    let folder = SyncFolder::init(sync.path()).expect("init sync folder");
    let listener = Arc::new(RecordingListener::default());
    let engine = CoreEngine::open(
        sync.path().to_string_lossy().into_owned(),
        cache.path().to_string_lossy().into_owned(),
        listener.clone(),
    )
    .expect("open engine");
    Harness {
        _sync: sync,
        _cache: cache,
        folder,
        listener,
        engine,
    }
}

/// Writes a text clip straight to disk the way another device's sync tool would.
fn write_external_clip(folder: &SyncFolder, index: i64, text: &str) -> String {
    let relative =
        history_relative_path(BASE_MS + index * 1_000, &blake3_hex(text.as_bytes()), "txt")
            .expect("history relative path");
    atomic_write(&folder.root().join(&relative), text.as_bytes()).expect("write fixture");
    relative.to_string_lossy().into_owned()
}

fn count_matches(events: &[CoreEvent], pred: impl Fn(&CoreEvent) -> bool) -> usize {
    events.iter().filter(|event| pred(event)).count()
}

fn is_history_added(event: &CoreEvent) -> bool {
    matches!(event, CoreEvent::HistoryChanged { added: 1, .. })
}

#[test]
fn open_indexes_existing_clips_and_reports_paths() {
    let sync = TempDir::new().expect("sync temp dir");
    let cache = TempDir::new().expect("cache temp dir");
    let folder = SyncFolder::init(sync.path()).expect("init sync folder");
    write_external_clip(&folder, 0, "first");
    write_external_clip(&folder, 1, "second");

    let listener = Arc::new(RecordingListener::default());
    let engine = CoreEngine::open(
        sync.path().to_string_lossy().into_owned(),
        cache.path().to_string_lossy().into_owned(),
        listener.clone(),
    )
    .expect("open engine");

    assert_eq!(
        engine.sync_folder_path(),
        sync.path().to_string_lossy().into_owned()
    );
    assert_eq!(
        engine.cache_dir_path(),
        cache.path().to_string_lossy().into_owned()
    );
    assert!(Path::new(&engine.cache_dir_path())
        .join("index.db")
        .exists());
    let initial_added: u32 = listener
        .take()
        .iter()
        .filter_map(|event| match event {
            CoreEvent::HistoryChanged { added, .. } => Some(*added),
            _ => None,
        })
        .sum();
    assert_eq!(
        initial_added, 2,
        "the initial reconcile is reported before open returns"
    );
    let stats = engine.stats().expect("stats");
    assert_eq!(stats.history_count, 2);
    assert_eq!(stats.total_bytes, ("first".len() + "second".len()) as u64);
}

#[test]
fn open_rejects_cache_dir_inside_sync_folder() {
    let sync = TempDir::new().expect("sync temp dir");
    SyncFolder::init(sync.path()).expect("init sync folder");
    let inside = sync.path().join("history");

    let err = match CoreEngine::open(
        sync.path().to_string_lossy().into_owned(),
        inside.to_string_lossy().into_owned(),
        Arc::new(RecordingListener::default()),
    ) {
        Ok(_) => panic!("cache dir inside the sync folder must be rejected"),
        Err(err) => err,
    };
    assert!(matches!(err, CoreError::InvalidPath { .. }));
}

#[test]
fn history_overview_splits_pinned_visible_and_fold_groups() {
    let harness = open_engine();
    for index in 0..25 {
        write_external_clip(&harness.folder, index, &format!("clip {index}"));
    }
    harness.engine.reconcile().expect("reconcile");
    harness.listener.take();

    let newest = history_relative_path(BASE_MS + 24 * 1_000, &blake3_hex(b"clip 24"), "txt")
        .expect("newest path")
        .to_string_lossy()
        .into_owned();
    let moved = harness.engine.pin_clip(newest).expect("pin");
    assert!(moved.to_relative_path.starts_with("pinned/"));

    let overview = harness.engine.history_overview().expect("overview");
    assert_eq!(overview.pinned.len(), 1);
    assert_eq!(overview.pinned[0].zone, ClipZone::Pinned);
    assert_eq!(overview.visible_history.len(), 10);
    assert_eq!(
        overview.visible_history[0].preview_text, "clip 23",
        "visible history is newest first"
    );
    assert_eq!(overview.total_history_count, 24);
    assert_eq!(overview.fold_groups.len(), 2);
    assert_eq!(
        (overview.fold_groups[0].count, overview.fold_groups[1].count),
        (10, 4)
    );

    let group = harness.engine.fold_group_clips(1).expect("fold group");
    assert_eq!(group.len(), 4);
    assert_eq!(group[0].preview_text, "clip 3");

    let events = harness.listener.take();
    assert_eq!(
        count_matches(&events, |e| matches!(
            e,
            CoreEvent::PinnedChanged { added: 1, .. }
        )),
        1
    );
    assert_eq!(
        count_matches(&events, |e| matches!(
            e,
            CoreEvent::HistoryChanged { removed: 1, .. }
        )),
        1
    );
}

#[test]
fn write_text_clip_indexes_dedups_and_emits_events() {
    let harness = open_engine();
    harness.listener.take();

    let outcome = harness
        .engine
        .write_text_clip("hello world".into(), WriteClipOptions::default())
        .expect("write");
    let ClipWriteOutcome::Written(written) = outcome else {
        panic!("first write must create a clip");
    };
    assert!(written.relative_path.starts_with("history/"));
    assert_eq!(written.hash, blake3_hex(b"hello world"));
    assert_eq!(
        harness
            .engine
            .load_clip_text(written.relative_path.clone())
            .expect("load"),
        "hello world"
    );
    assert_eq!(
        count_matches(&harness.listener.take(), is_history_added),
        1,
        "writes are reported synchronously, with no self-write echo from the watcher"
    );

    let duplicate = harness
        .engine
        .write_text_clip("hello world".into(), WriteClipOptions::default())
        .expect("duplicate write");
    let ClipWriteOutcome::Written(replacement) = duplicate else {
        panic!("a newer duplicate replaces the older clip: {duplicate:?}");
    };
    assert_eq!(
        replacement.replaced_paths,
        vec![written.relative_path.clone()],
        "duplicate content replaces the older clip instead of keeping two copies"
    );
    assert_eq!(harness.engine.stats().expect("stats").history_count, 1);
    assert!(
        !harness.folder.root().join(&written.relative_path).exists(),
        "the replaced clip file is deleted from disk"
    );
}

#[test]
fn write_text_clip_with_sidecar_records_origin_and_timestamp() {
    let harness = open_engine();
    harness.listener.take();

    let outcome = harness
        .engine
        .write_text_clip(
            "from safari".into(),
            WriteClipOptions {
                created_at_ms: Some(BASE_MS),
                sidecar: SidecarOption::Enabled(ClipOrigin {
                    source_app: Some("com.apple.Safari".into()),
                    source_app_name: Some("Safari".into()),
                    device: Some("studio-mac".into()),
                }),
            },
        )
        .expect("write");
    let ClipWriteOutcome::Written(written) = outcome else {
        panic!("write must create a clip");
    };
    assert_eq!(written.created_at_ms, BASE_MS);
    assert!(
        written.sidecar_relative_path.is_some(),
        "sidecar path is reported"
    );

    let results = harness
        .engine
        .search("safari".into(), SearchScope::ClipsOnly, 10)
        .expect("search");
    assert_eq!(results.clips.len(), 1);
    assert_eq!(
        results.clips[0].source_app.as_deref(),
        Some("com.apple.Safari")
    );
    assert_eq!(results.clips[0].device.as_deref(), Some("studio-mac"));
    assert_eq!(results.clips[0].created_at_ms, BASE_MS);
    assert_eq!(
        harness
            .engine
            .thumbnail_path(results.clips[0].hash.clone())
            .expect("thumbnail path"),
        None,
        "text clips never have thumbnails"
    );
}

#[test]
fn write_text_clip_rejects_oversized_payload() {
    let harness = open_engine();
    let text = "x".repeat(10 * 1024 * 1024 + 1);

    let err = harness
        .engine
        .write_text_clip(text, WriteClipOptions::default())
        .expect_err("oversized text");
    assert!(
        matches!(
            err,
            CoreError::PayloadTooLarge {
                kind: foldclip_ffi::ClipKind::Text,
                byte_size,
                max_bytes,
                } if byte_size == 10 * 1024 * 1024 + 1
                    && max_bytes == 10 * 1024 * 1024
        ),
        "unexpected error: {err:?}"
    );
    assert_eq!(harness.engine.stats().expect("stats").history_count, 0);
}

#[test]
fn write_image_clip_rejects_undecodable_bytes() {
    let harness = open_engine();

    let err = harness
        .engine
        .write_image_clip(b"not an image".to_vec(), WriteClipOptions::default())
        .expect_err("invalid image");
    assert!(matches!(err, CoreError::InvalidImage { .. }));
}

#[test]
fn unpin_moves_clip_back_to_history() {
    let harness = open_engine();
    write_external_clip(&harness.folder, 0, "to pin");
    harness.engine.reconcile().expect("reconcile");
    harness.listener.take();
    let relative = history_relative_path(BASE_MS, &blake3_hex(b"to pin"), "txt")
        .expect("path")
        .to_string_lossy()
        .into_owned();

    let pinned = harness.engine.pin_clip(relative).expect("pin");
    let moved_back = harness
        .engine
        .unpin_clip(pinned.to_relative_path.clone())
        .expect("unpin");
    assert_eq!(moved_back.from_relative_path, pinned.to_relative_path);
    assert!(moved_back.to_relative_path.starts_with("history/"));

    let overview = harness.engine.history_overview().expect("overview");
    assert!(overview.pinned.is_empty());
    assert_eq!(overview.visible_history.len(), 1);
    assert_eq!(harness.engine.stats().expect("stats").pinned_count, 0);
}

#[test]
fn reconcile_picks_up_external_changes() {
    let harness = open_engine();
    write_external_clip(&harness.folder, 0, "synced from phone");
    write_external_clip(&harness.folder, 1, "synced from tablet");

    harness.engine.reconcile().expect("reconcile");

    let stats = harness.engine.stats().expect("stats");
    assert_eq!(stats.history_count, 2);
    let events = harness.listener.take();
    let added: u32 = events
        .iter()
        .map(|event| match event {
            CoreEvent::HistoryChanged { added, .. } => *added,
            _ => 0,
        })
        .sum();
    assert_eq!(
        added, 2,
        "each clip is reported once across watcher and explicit reconcile"
    );
}

#[test]
fn search_splits_clips_and_snippets_by_scope() {
    let harness = open_engine();
    harness
        .engine
        .write_text_clip("alpha note".into(), WriteClipOptions::default())
        .expect("write clip");
    let group = harness
        .engine
        .create_snippet_group(CreateSnippetGroupRequest {
            name: "Work".into(),
            order: None,
            enabled: true,
        })
        .expect("group");
    harness
        .engine
        .create_snippet(CreateSnippetRequest {
            group_id: group.id.clone(),
            title: "Greeting".into(),
            body: "alpha snippet".into(),
            order: None,
            enabled: true,
        })
        .expect("snippet");
    harness.listener.take();

    let both = harness
        .engine
        .search("alpha".into(), SearchScope::ClipsAndSnippets, 50)
        .expect("search both");
    assert_eq!(both.clips.len(), 1);
    assert_eq!(both.snippets.len(), 1);
    assert_eq!(both.snippets[0].group_name, "Work");

    let snippets = harness
        .engine
        .search("alpha".into(), SearchScope::SnippetsOnly, 50)
        .expect("search snippets");
    assert!(snippets.clips.is_empty());
    assert_eq!(snippets.snippets.len(), 1);

    let clips = harness
        .engine
        .search("alpha".into(), SearchScope::ClipsOnly, 50)
        .expect("search clips");
    assert_eq!(clips.clips.len(), 1);
    assert!(clips.snippets.is_empty());
}

#[test]
fn snippet_crud_round_trip_emits_snippets_changed() {
    let harness = open_engine();
    harness.listener.take();

    let group = harness
        .engine
        .create_snippet_group(CreateSnippetGroupRequest {
            name: "Emails".into(),
            order: None,
            enabled: true,
        })
        .expect("create group");
    assert!(!group.id.is_empty());
    assert_eq!(group.snippet_count, 0);

    let snippet = harness
        .engine
        .create_snippet(CreateSnippetRequest {
            group_id: group.id.clone(),
            title: "Sign-off".into(),
            body: "Best regards".into(),
            order: None,
            enabled: true,
        })
        .expect("create snippet");
    assert_eq!(snippet.body, "Best regards");
    assert_eq!(snippet.summary.group_name, "Emails");
    assert_eq!(
        harness
            .engine
            .read_snippet(snippet.summary.relative_path.clone())
            .expect("read")
            .body,
        "Best regards"
    );

    let updated = harness
        .engine
        .update_snippet(
            snippet.summary.relative_path.clone(),
            UpdateSnippetRequest {
                title: Some("Closing".into()),
                body: Some("Cheers".into()),
                order: OrderUpdate::Keep,
                enabled: None,
            },
        )
        .expect("update snippet");
    assert_eq!(updated.summary.title, "Closing");
    assert_eq!(updated.body, "Cheers");

    let groups = harness.engine.list_snippet_groups().expect("groups");
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].snippet_count, 1);
    let snippets = harness.engine.list_snippets().expect("snippets");
    assert_eq!(snippets.len(), 1);
    assert_eq!(snippets[0].summary.title, "Closing");
    assert_eq!(harness.engine.stats().expect("stats").snippet_count, 1);

    let events = harness.listener.take();
    assert_eq!(
        count_matches(&events, |e| matches!(
            e,
            CoreEvent::SnippetsChanged { added: 1, .. }
        )),
        1,
        "snippet creation reports one addition; an empty group has no snippet rows to count"
    );
    assert_eq!(
        count_matches(&events, |e| matches!(
            e,
            CoreEvent::SnippetsChanged { updated: 1, .. }
        )),
        1
    );

    harness
        .engine
        .delete_snippet(snippet.summary.relative_path.clone())
        .expect("delete snippet");
    assert!(matches!(
        harness
            .engine
            .read_snippet(snippet.summary.relative_path.clone()),
        Err(CoreError::NotFound { .. })
    ));
    harness
        .engine
        .delete_snippet_group(group.id.clone())
        .expect("delete group");
    assert!(harness
        .engine
        .list_snippet_groups()
        .expect("groups")
        .is_empty());
    assert_eq!(harness.engine.stats().expect("stats").snippet_count, 0);
    assert_eq!(
        count_matches(&harness.listener.take(), |e| matches!(
            e,
            CoreEvent::SnippetsChanged { removed: 1, .. }
        )),
        1,
        "snippet deletion reports one removal; deleting the now-empty group has no snippet rows to count"
    );
}

#[test]
fn unknown_paths_surface_as_not_found() {
    let harness = open_engine();

    assert!(matches!(
        harness
            .engine
            .load_clip_text("history/2099/01/01/x.txt".into()),
        Err(CoreError::NotFound { .. })
    ));
    assert!(matches!(
        harness.engine.pin_clip("history/2099/01/01/x.txt".into()),
        Err(CoreError::NotFound { .. })
    ));
    assert!(matches!(
        harness.engine.update_snippet_group(
            "missing".into(),
            UpdateSnippetGroupRequest {
                name: None,
                order: OrderUpdate::Keep,
                enabled: None,
            },
        ),
        Err(CoreError::NotFound { .. })
    ));
}

#[test]
fn gc_and_trim_memory_are_safe_on_a_fresh_folder() {
    let harness = open_engine();

    let report = harness.engine.run_gc().expect("gc");
    assert_eq!(report.clips_removed, 0);
    harness.engine.trim_memory().expect("trim");
}

#[test]
fn config_round_trip_warns_and_close_is_idempotent() {
    let harness = open_engine();
    let initial = harness.engine.config().expect("initial config");
    assert!(!initial.existed, "SyncFolder::init leaves config.toml lazy");
    assert_eq!(initial.config.schema, 1);
    assert!(initial.warnings.is_empty());

    let mut updated = initial.config.clone();
    updated.history.max_items = 42;
    let saved = harness
        .engine
        .update_config(updated.clone())
        .expect("update config");
    assert!(saved.existed);
    assert_eq!(saved.config, updated);
    assert!(saved.warnings.is_empty());
    let on_disk = std::fs::read_to_string(harness.folder.config_path()).expect("read config.toml");
    assert!(on_disk.contains("max_items = 42"));

    let mut zero_limit = updated.clone();
    zero_limit.history.max_text_size_mb = 0;
    assert!(matches!(
        harness.engine.update_config(zero_limit),
        Err(CoreError::InvalidConfig { .. })
    ));
    let mut zero_group_size = updated.clone();
    zero_group_size.display.fold_group_size = 0;
    assert!(matches!(
        harness.engine.update_config(zero_group_size),
        Err(CoreError::InvalidConfig { .. })
    ));
    let mut unlimited = updated.clone();
    unlimited.history.max_items = 0;
    let unlimited_saved = harness
        .engine
        .update_config(unlimited.clone())
        .expect("max_items = 0 means unlimited and is accepted");
    assert_eq!(unlimited_saved.config, unlimited);
    assert_eq!(unlimited_saved.config.history.max_items, 0);
    let mut zero_schema = updated;
    zero_schema.schema = 0;
    assert!(matches!(
        harness.engine.update_config(zero_schema),
        Err(CoreError::InvalidConfig { .. })
    ));

    std::fs::write(
        harness.folder.config_path(),
        "schema = 1\n[history]\nmax_items = \"many\"\n",
    )
    .expect("write malformed config");
    let malformed = harness
        .engine
        .config()
        .expect("malformed config still loads");
    assert!(malformed.existed);
    assert!(
        !malformed.warnings.is_empty(),
        "malformed fields report fallback warnings"
    );
    assert_eq!(malformed.config.history.max_items, 1000);

    harness.engine.close();
    harness.engine.close();
    assert_eq!(
        harness
            .engine
            .stats()
            .expect("stats after close")
            .history_count,
        0
    );
}
