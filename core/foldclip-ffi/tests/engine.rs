//! Integration tests driving the UniFFI `CoreEngine` exactly as the native clients do.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use foldclip_core::{atomic_write, blake3_hex, history_relative_path, SyncFolder, WATCH_DEBOUNCE};
use foldclip_ffi::{
    ClearHistoryReport, ClipOrigin, ClipWriteOutcome, ClipZone, CoreEngine, CoreError, CoreEvent,
    CoreEventListener, CreateSnippetGroupRequest, CreateSnippetRequest, ExternalImportClip,
    ExternalImportClipPayload, ExternalImportRequest, ExternalImportSnippet,
    ExternalImportSnippetGroup, OrderUpdate, PromoteClipOutcome, PromoteSkipReason, SearchScope,
    SidecarOption, UpdateSnippetGroupRequest, UpdateSnippetRequest, WriteClipOptions,
};
use tempfile::TempDir;

/// Base fixture timestamp (2023-11-14T22:13:20Z); fixtures step by one second.
const BASE_MS: i64 = 1_700_000_000_000;

const SAMPLE_PNG_A: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0,
    0, 0, 144, 119, 83, 222, 0, 0, 0, 12, 73, 68, 65, 84, 120, 156, 99, 184, 163, 161, 1, 0, 3, 16,
    1, 45, 46, 142, 37, 218, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

const SAMPLE_PNG_B: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0,
    0, 0, 144, 119, 83, 222, 0, 0, 0, 12, 73, 68, 65, 84, 120, 156, 99, 208, 168, 184, 3, 0, 2, 72,
    1, 125, 154, 169, 43, 191, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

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
fn all_history_clips_lists_full_history_newest_first_without_pinned_or_snippets() {
    let harness = open_engine();
    harness.listener.take();

    // 25 synced text clips, then two sharing one timestamp so the tie-break is observable.
    for index in 0..25 {
        write_external_clip(&harness.folder, index, &format!("clip {index}"));
    }
    let tie_paths: Vec<String> = ["tie a", "tie b"]
        .into_iter()
        .map(|text| {
            history_relative_path(BASE_MS + 26_000, &blake3_hex(text.as_bytes()), "txt")
                .expect("tie path")
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    for (text, relative) in ["tie a", "tie b"].into_iter().zip(&tie_paths) {
        atomic_write(&harness.folder.root().join(relative), text.as_bytes()).expect("tie fixture");
    }
    harness.engine.reconcile().expect("reconcile");

    let ClipWriteOutcome::Written(file_clip) = harness
        .engine
        .write_file_clip(
            vec!["/tmp/a.txt".into(), "/tmp/b.txt".into()],
            WriteClipOptions {
                created_at_ms: Some(BASE_MS + 27_000),
                sidecar: SidecarOption::Disabled,
            },
        )
        .expect("write file clip")
    else {
        panic!("expected Written outcome");
    };
    let ClipWriteOutcome::Written(image_clip) = harness
        .engine
        .write_image_clip(
            SAMPLE_PNG_A.to_vec(),
            WriteClipOptions {
                created_at_ms: Some(BASE_MS + 30_000),
                sidecar: SidecarOption::Disabled,
            },
        )
        .expect("write image clip")
    else {
        panic!("expected Written outcome");
    };
    harness.listener.take();

    let clips = harness
        .engine
        .all_history_clips()
        .expect("all History Clips");
    assert_eq!(
        clips.len(),
        29,
        "every History Clip is returned, not one page"
    );
    assert!(
        clips.iter().all(|clip| clip.zone == ClipZone::History),
        "pinned clips are not part of the history listing"
    );

    // Newest first: image (t+30s), file clip (t+27s), then the tied pair ordered by path.
    assert_eq!(clips[0].relative_path, image_clip.relative_path);
    assert_eq!(clips[0].kind, foldclip_ffi::ClipKind::Image);
    assert_eq!(clips[0].hash, blake3_hex(SAMPLE_PNG_A));
    assert!(clips[0].thumbnail_path.is_some());
    assert_eq!(clips[1].relative_path, file_clip.relative_path);
    assert_eq!(clips[1].kind, foldclip_ffi::ClipKind::File);
    assert_eq!(clips[1].file_count, Some(2));
    assert_eq!(clips[1].first_file_path.as_deref(), Some("/tmp/a.txt"));
    let mut tie_sorted = tie_paths.clone();
    tie_sorted.sort();
    assert_eq!(
        (
            clips[2].relative_path.as_str(),
            clips[3].relative_path.as_str()
        ),
        (tie_sorted[0].as_str(), tie_sorted[1].as_str()),
        "same-timestamp clips are ordered by relative path"
    );
    assert_eq!(clips[2].created_at_ms, BASE_MS + 26_000);
    assert_eq!(clips[3].created_at_ms, BASE_MS + 26_000);
    let previews: Vec<&str> = clips[4..]
        .iter()
        .map(|clip| clip.preview_text.as_str())
        .collect();
    let expected: Vec<String> = (0..25).rev().map(|index| format!("clip {index}")).collect();
    assert_eq!(previews, expected);

    // Pinning removes the clip from history; unpinning puts it back at its rank.
    let clip_24 = history_relative_path(BASE_MS + 24 * 1_000, &blake3_hex(b"clip 24"), "txt")
        .expect("clip 24 path")
        .to_string_lossy()
        .into_owned();
    let pinned = harness.engine.pin_clip(clip_24.clone()).expect("pin");
    let clips = harness.engine.all_history_clips().expect("after pin");
    assert_eq!(clips.len(), 28);
    assert!(!clips.iter().any(|clip| clip.preview_text == "clip 24"));
    harness
        .engine
        .unpin_clip(pinned.to_relative_path)
        .expect("unpin");
    let clips = harness.engine.all_history_clips().expect("after unpin");
    assert_eq!(clips.len(), 29);
    assert_eq!(clips[4].preview_text, "clip 24");

    // Deleting a clip and adding a snippet keep the listing history-only.
    let clip_5 = history_relative_path(BASE_MS + 5 * 1_000, &blake3_hex(b"clip 5"), "txt")
        .expect("clip 5 path")
        .to_string_lossy()
        .into_owned();
    harness.engine.delete_clip(clip_5).expect("delete");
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
            group_id: group.id,
            title: "Greeting".into(),
            body: "clip 5".into(),
            order: None,
            enabled: true,
        })
        .expect("snippet");
    let clips = harness.engine.all_history_clips().expect("after delete");
    assert_eq!(clips.len(), 28);
    assert!(!clips.iter().any(|clip| clip.preview_text == "clip 5"));
    let stats = harness.engine.stats().expect("stats");
    assert_eq!(stats.snippet_count, 1);
}

#[test]
fn write_text_clip_indexes_dedups_and_emits_events() {
    let harness = open_engine();
    harness.listener.take();

    let outcome = harness
        .engine
        .write_text_clip(
            "hello world".into(),
            WriteClipOptions {
                created_at_ms: Some(BASE_MS),
                sidecar: SidecarOption::Disabled,
            },
        )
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
        .write_text_clip(
            "hello world".into(),
            WriteClipOptions {
                created_at_ms: Some(BASE_MS + 1_000),
                sidecar: SidecarOption::Disabled,
            },
        )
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
    assert!(
        updated.summary.relative_path.ends_with("/Closing.md"),
        "a title change renames the file: {}",
        updated.summary.relative_path
    );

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
            CoreEvent::SnippetsChanged {
                added: 1,
                updated: 0,
                removed: 0
            }
        )),
        1,
        "snippet creation reports one addition; an empty group has no snippet rows to count"
    );
    assert_eq!(
        count_matches(&events, |e| matches!(
            e,
            CoreEvent::SnippetsChanged { added: 1, updated: 0, removed: 1 }
        )),
        1,
        "a title change renames the file; the reconcile diff keys snippets by path, so it reports one addition and one removal"
    );

    harness
        .engine
        .delete_snippet(updated.summary.relative_path.clone())
        .expect("delete snippet");
    assert!(matches!(
        harness
            .engine
            .read_snippet(updated.summary.relative_path.clone()),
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
fn snippet_filename_follows_the_title_through_ffi() {
    let harness = open_engine();
    harness.listener.take();

    let placeholder = foldclip_ffi::placeholder_snippet_title();
    assert_eq!(placeholder, "未命名片段");

    let snippet = harness
        .engine
        .create_snippet(CreateSnippetRequest {
            group_id: String::new(),
            title: placeholder,
            body: "hello".into(),
            order: None,
            enabled: true,
        })
        .expect("create placeholder snippet");
    assert_eq!(snippet.summary.relative_path, "snippets/未命名片段.md");

    let updated = harness
        .engine
        .update_snippet(
            snippet.summary.relative_path.clone(),
            UpdateSnippetRequest {
                title: Some("理解问题1".into()),
                body: None,
                order: OrderUpdate::Keep,
                enabled: None,
            },
        )
        .expect("rename placeholder");
    assert_eq!(updated.summary.relative_path, "snippets/理解问题1.md");
    assert_eq!(updated.summary.title, "理解问题1");
    assert_eq!(updated.body, "hello");
    assert_eq!(
        std::fs::read_to_string(harness.folder.root().join("snippets/理解问题1.md")).expect("read"),
        "hello"
    );
    assert!(matches!(
        harness
            .engine
            .read_snippet(snippet.summary.relative_path.clone()),
        Err(CoreError::NotFound { .. })
    ));

    let snippets = harness.engine.list_snippets().expect("snippets");
    assert_eq!(snippets.len(), 1);
    assert_eq!(snippets[0].summary.relative_path, "snippets/理解问题1.md");
    let hits = harness
        .engine
        .search("理解问题1".into(), SearchScope::SnippetsOnly, 50)
        .expect("search");
    assert_eq!(hits.snippets.len(), 1);
    assert_eq!(hits.snippets[0].title, "理解问题1");
    assert_eq!(hits.snippets[0].relative_path, "snippets/理解问题1.md");

    // A second title change renames again: the file follows every title, not just the first.
    let renamed_again = harness
        .engine
        .update_snippet(
            updated.summary.relative_path.clone(),
            UpdateSnippetRequest {
                title: Some("理解问题2".into()),
                body: None,
                order: OrderUpdate::Keep,
                enabled: None,
            },
        )
        .expect("rename again");
    assert_eq!(renamed_again.summary.relative_path, "snippets/理解问题2.md");
    assert!(matches!(
        harness
            .engine
            .read_snippet(updated.summary.relative_path.clone()),
        Err(CoreError::NotFound { .. })
    ));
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
    assert_eq!(malformed.config.history.max_items, 10_000);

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

fn header_only_png(width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    out.extend_from_slice(&13u32.to_be_bytes());
    out.extend_from_slice(b"IHDR");
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(&height.to_be_bytes());
    out.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    out
}

fn wait_for_thumbnail(engine: &CoreEngine, hash: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(path) = engine
            .thumbnail_path(hash.to_owned())
            .expect("thumbnail path")
        {
            return path;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for thumbnail {hash}"
        );
        thread::sleep(Duration::from_millis(10));
    }
}
#[test]
fn image_summary_exposes_thumbnail_path_before_generation() {
    let harness = open_engine();
    let outcome = harness
        .engine
        .write_image_clip(header_only_png(16, 16), WriteClipOptions::default())
        .expect("write header-only image");
    let ClipWriteOutcome::Written(written) = outcome else {
        panic!("image must be written");
    };

    let overview = harness.engine.history_overview().expect("overview");
    let summary = overview
        .visible_history
        .iter()
        .find(|clip| clip.relative_path == written.relative_path)
        .expect("written image in overview");
    let thumbnail = summary
        .thumbnail_path
        .as_deref()
        .expect("thumbnail path is exposed before generation");
    let expected = Path::new(&harness.engine.cache_dir_path())
        .join("thumbnails")
        .join(format!("{}.webp", written.hash));
    assert_eq!(Path::new(thumbnail), expected);
    assert!(Path::new(thumbnail).is_absolute());
    assert!(!Path::new(thumbnail).exists());
    assert_eq!(
        harness
            .engine
            .thumbnail_path(written.hash)
            .expect("thumbnail path"),
        None
    );
}

#[test]
fn relative_open_paths_produce_absolute_paths_and_thumbnail() {
    let cwd = std::env::current_dir().expect("current dir");
    let sync = tempfile::tempdir_in(&cwd).expect("sync temp dir");
    let cache = tempfile::tempdir_in(&cwd).expect("cache temp dir");
    let sync_rel = sync
        .path()
        .strip_prefix(&cwd)
        .expect("sync dir relative to cwd")
        .to_string_lossy()
        .into_owned();
    let cache_rel = cache
        .path()
        .strip_prefix(&cwd)
        .expect("cache dir relative to cwd")
        .to_string_lossy()
        .into_owned();

    let engine = CoreEngine::open(sync_rel, cache_rel, Arc::new(RecordingListener::default()))
        .expect("open with relative paths");
    assert_eq!(Path::new(&engine.sync_folder_path()), sync.path());
    assert_eq!(Path::new(&engine.cache_dir_path()), cache.path());

    let outcome = engine
        .write_image_clip(SAMPLE_PNG_A.to_vec(), WriteClipOptions::default())
        .expect("write image");
    let ClipWriteOutcome::Written(written) = outcome else {
        panic!("image must be written");
    };
    let thumbnail = wait_for_thumbnail(&engine, &written.hash);
    let expected = cache
        .path()
        .join("thumbnails")
        .join(format!("{}.webp", written.hash));
    assert_eq!(Path::new(&thumbnail), expected);
    assert!(Path::new(&thumbnail).is_absolute());
    let overview = engine.history_overview().expect("overview");
    let summary = overview
        .visible_history
        .iter()
        .find(|clip| clip.relative_path == written.relative_path)
        .expect("written image in overview");
    assert_eq!(summary.thumbnail_path.as_deref(), Some(thumbnail.as_str()));
}

#[test]
fn image_summaries_expose_absolute_thumbnails_and_load_delete_roundtrip() {
    let harness = open_engine();
    let mut config = harness.engine.config().expect("config").config;
    config.display.default_visible_history = 1;
    config.display.fold_group_size = 10;
    harness
        .engine
        .update_config(config)
        .expect("update display config");
    harness.listener.take();

    let first = harness
        .engine
        .write_image_clip(
            SAMPLE_PNG_A.to_vec(),
            WriteClipOptions {
                created_at_ms: Some(BASE_MS),
                sidecar: SidecarOption::Enabled(ClipOrigin {
                    source_app: None,
                    source_app_name: Some("CameraApp".into()),
                    device: None,
                }),
            },
        )
        .expect("write first image");
    let ClipWriteOutcome::Written(first) = first else {
        panic!("first image must be written");
    };
    let second = harness
        .engine
        .write_image_clip(
            SAMPLE_PNG_B.to_vec(),
            WriteClipOptions {
                created_at_ms: Some(BASE_MS + 1_000),
                sidecar: SidecarOption::Disabled,
            },
        )
        .expect("write second image");
    let ClipWriteOutcome::Written(second) = second else {
        panic!("second image must be written");
    };

    let first_thumbnail = wait_for_thumbnail(&harness.engine, &first.hash);
    let second_thumbnail = wait_for_thumbnail(&harness.engine, &second.hash);
    let cache_dir = Path::new(&harness.engine.cache_dir_path()).to_path_buf();
    assert_eq!(
        Path::new(&first_thumbnail),
        cache_dir
            .join("thumbnails")
            .join(format!("{}.webp", first.hash))
    );
    assert_eq!(
        Path::new(&second_thumbnail),
        cache_dir
            .join("thumbnails")
            .join(format!("{}.webp", second.hash))
    );
    assert!(Path::new(&first_thumbnail).is_absolute());
    assert!(Path::new(&first_thumbnail).is_file());

    let overview = harness.engine.history_overview().expect("overview");
    assert_eq!(overview.visible_history.len(), 1);
    assert_eq!(
        overview.visible_history[0].relative_path,
        second.relative_path
    );
    assert_eq!(
        overview.visible_history[0].thumbnail_path.as_deref(),
        Some(second_thumbnail.as_str())
    );
    let group = harness.engine.fold_group_clips(0).expect("fold group");
    assert_eq!(group.len(), 1);
    assert_eq!(group[0].relative_path, first.relative_path);
    assert_eq!(
        group[0].thumbnail_path.as_deref(),
        Some(first_thumbnail.as_str())
    );

    let search = harness
        .engine
        .search("CameraApp".into(), SearchScope::ClipsOnly, 10)
        .expect("search");
    assert_eq!(search.clips.len(), 1);
    assert_eq!(search.clips[0].relative_path, first.relative_path);
    assert_eq!(
        search.clips[0].thumbnail_path.as_deref(),
        Some(first_thumbnail.as_str())
    );

    assert_eq!(
        harness
            .engine
            .load_clip_image(first.relative_path.clone())
            .expect("load image"),
        SAMPLE_PNG_A
    );
    let text_rel = write_external_clip(&harness.folder, 5, "not an image");
    harness.engine.reconcile().expect("reconcile text");
    assert!(matches!(
        harness.engine.load_clip_image(text_rel),
        Err(CoreError::InvalidPath { .. })
    ));
    assert!(matches!(
        harness
            .engine
            .load_clip_image("history/2099/01/01/missing.png".into()),
        Err(CoreError::NotFound { .. })
    ));

    harness.listener.take();
    harness
        .engine
        .delete_clip(first.relative_path.clone())
        .expect("delete first image");
    assert!(!harness.folder.root().join(&first.relative_path).exists());
    assert!(!Path::new(&first_thumbnail).exists());
    assert_eq!(
        harness
            .engine
            .thumbnail_path(first.hash.clone())
            .expect("thumbnail path"),
        None
    );
    let events = harness.listener.take();
    assert_eq!(
        count_matches(&events, |event| matches!(
            event,
            CoreEvent::HistoryChanged { removed: 1, .. }
        )),
        1
    );
    assert!(matches!(
        harness.engine.load_clip_image(first.relative_path.clone()),
        Err(CoreError::NotFound { .. })
    ));
    assert!(matches!(
        harness.engine.delete_clip(first.relative_path),
        Err(CoreError::NotFound { .. })
    ));
    assert!(matches!(
        harness
            .engine
            .delete_clip("history/../pinned/secret.txt".into()),
        Err(CoreError::InvalidPath { .. })
    ));
}

#[test]
fn delete_clip_removes_sidecar_and_emits_single_removal() {
    let harness = open_engine();
    harness.listener.take();
    let outcome = harness
        .engine
        .write_text_clip(
            "delete with sidecar".into(),
            WriteClipOptions {
                created_at_ms: Some(BASE_MS),
                sidecar: SidecarOption::Enabled(ClipOrigin {
                    source_app: Some("com.example.app".into()),
                    source_app_name: Some("Example".into()),
                    device: None,
                }),
            },
        )
        .expect("write text with sidecar");
    let ClipWriteOutcome::Written(written) = outcome else {
        panic!("text clip must be written");
    };
    let sidecar = written
        .sidecar_relative_path
        .clone()
        .expect("sidecar must be written");
    assert!(harness.folder.root().join(&written.relative_path).is_file());
    assert!(harness.folder.root().join(&sidecar).is_file());
    harness.listener.take();

    harness
        .engine
        .delete_clip(written.relative_path.clone())
        .expect("delete clip");
    assert!(!harness.folder.root().join(&written.relative_path).exists());
    assert!(!harness.folder.root().join(&sidecar).exists());
    assert_eq!(harness.engine.stats().expect("stats").history_count, 0);
    let events = harness.listener.take();
    assert_eq!(
        count_matches(&events, |event| matches!(
            event,
            CoreEvent::HistoryChanged { removed: 1, .. }
        )),
        1
    );

    assert!(matches!(
        harness.engine.delete_clip(written.relative_path),
        Err(CoreError::NotFound { .. })
    ));
    assert!(matches!(
        harness.engine.delete_clip(sidecar),
        Err(CoreError::InvalidPath { .. })
    ));
    assert!(matches!(
        harness.engine.delete_clip("snippets/group/note.md".into()),
        Err(CoreError::InvalidPath { .. })
    ));
}

#[test]
fn clear_history_removes_only_history_updates_overview_and_suppresses_echo() {
    let harness = open_engine();
    harness.listener.take();

    let old_clip = harness
        .engine
        .write_text_clip(
            "history item one".into(),
            WriteClipOptions {
                created_at_ms: Some(BASE_MS),
                sidecar: SidecarOption::Enabled(ClipOrigin {
                    source_app: Some("com.example.app".into()),
                    source_app_name: Some("Example".into()),
                    device: Some("Mac".into()),
                }),
            },
        )
        .expect("write history item 1");
    let ClipWriteOutcome::Written(old_clip) = old_clip else {
        panic!("expected Written");
    };
    let _ = harness
        .engine
        .write_text_clip(
            "history item two".into(),
            WriteClipOptions {
                created_at_ms: Some(BASE_MS + 1_000),
                sidecar: SidecarOption::Disabled,
            },
        )
        .expect("write history item 2");

    let to_pin = harness
        .engine
        .write_text_clip(
            "keep me pinned".into(),
            WriteClipOptions {
                created_at_ms: Some(BASE_MS + 2_000),
                sidecar: SidecarOption::Disabled,
            },
        )
        .expect("write clip to pin");
    let ClipWriteOutcome::Written(to_pin) = to_pin else {
        panic!("expected Written");
    };
    let pinned = harness
        .engine
        .pin_clip(to_pin.relative_path)
        .expect("pin clip");

    let group = harness
        .engine
        .create_snippet_group(CreateSnippetGroupRequest {
            name: "Snippets".into(),
            order: Some(1),
            enabled: true,
        })
        .expect("create snippet group");
    let snippet = harness
        .engine
        .create_snippet(CreateSnippetRequest {
            group_id: group.id,
            title: "Keep".into(),
            body: "snippet body".into(),
            order: Some(1),
            enabled: true,
        })
        .expect("create snippet");

    harness.listener.take();

    let report = harness.engine.clear_history().expect("clear history");
    assert_eq!(
        report,
        ClearHistoryReport {
            clips_removed: 2,
            sidecars_removed: 1,
            conflict_copies_removed: 0,
            thumbnails_removed: 0,
            empty_date_dirs_removed: 1,
        }
    );

    let overview = harness.engine.history_overview().expect("overview");
    assert_eq!(overview.total_history_count, 0);
    assert!(overview.visible_history.is_empty());
    assert_eq!(overview.pinned.len(), 1);
    assert_eq!(overview.pinned[0].relative_path, pinned.to_relative_path);
    assert_eq!(harness.engine.list_snippets().expect("snippets").len(), 1);
    assert_eq!(
        harness
            .engine
            .read_snippet(snippet.summary.relative_path)
            .expect("read snippet")
            .body,
        "snippet body"
    );
    assert!(!harness.folder.root().join(&old_clip.relative_path).exists());

    // Exactly one HistoryChanged removal event and no delayed watcher echo.
    thread::sleep(WATCH_DEBOUNCE + Duration::from_millis(250));
    let events = harness.listener.take();
    assert_eq!(
        count_matches(&events, |event| matches!(
            event,
            CoreEvent::HistoryChanged { removed: 2, .. }
        )),
        1,
        "expected exactly one HistoryChanged(removed=2), got {events:?}"
    );
    assert_eq!(
        count_matches(&events, |event| matches!(
            event,
            CoreEvent::HistoryChanged { .. }
        )),
        1,
        "watcher must not emit duplicate events: {events:?}"
    );

    // Clearing an empty history emits no events.
    let empty_report = harness.engine.clear_history().expect("clear empty history");
    assert_eq!(empty_report, ClearHistoryReport::default());
    assert!(harness.listener.take().is_empty());
}

#[test]
fn promote_history_clip_promotes_to_top_skips_pinned_and_manual_and_suppresses_echo() {
    let harness = open_engine();
    harness.listener.take();

    let first = harness
        .engine
        .write_text_clip(
            "older clip".into(),
            WriteClipOptions {
                created_at_ms: Some(BASE_MS),
                sidecar: SidecarOption::Enabled(ClipOrigin {
                    source_app: Some("com.example.editor".into()),
                    source_app_name: Some("Editor".into()),
                    device: Some("Mac".into()),
                }),
            },
        )
        .expect("write older clip");
    let ClipWriteOutcome::Written(first) = first else {
        panic!("expected Written");
    };

    let second = harness
        .engine
        .write_text_clip(
            "newer clip".into(),
            WriteClipOptions {
                created_at_ms: Some(BASE_MS + 10_000),
                sidecar: SidecarOption::Disabled,
            },
        )
        .expect("write newer clip");
    let ClipWriteOutcome::Written(second) = second else {
        panic!("expected Written");
    };

    let to_pin = harness
        .engine
        .write_text_clip(
            "pinned clip".into(),
            WriteClipOptions {
                created_at_ms: Some(BASE_MS + 20_000),
                sidecar: SidecarOption::Disabled,
            },
        )
        .expect("write pinned clip");
    let ClipWriteOutcome::Written(to_pin) = to_pin else {
        panic!("expected Written");
    };
    let pinned = harness
        .engine
        .pin_clip(to_pin.relative_path)
        .expect("pin clip");
    harness.listener.take();

    // Promote older clip to current UTC timestamp (now top of history).
    let outcome = harness
        .engine
        .promote_history_clip(first.relative_path.clone())
        .expect("promote older clip");
    let PromoteClipOutcome::Promoted(moved) = outcome else {
        panic!("expected Promoted, got {outcome:?}");
    };
    assert_eq!(moved.from_relative_path, first.relative_path);
    assert!(moved.created_at_ms > second.created_at_ms);
    assert!(moved.to_sidecar_relative_path.is_some());

    let overview = harness.engine.history_overview().expect("overview");
    assert_eq!(
        overview.visible_history[0].relative_path,
        moved.to_relative_path
    );
    assert_eq!(overview.visible_history[0].preview_text, "older clip");
    assert_eq!(
        overview.visible_history[0].source_app.as_deref(),
        Some("com.example.editor")
    );
    assert_eq!(
        overview.visible_history[1].relative_path,
        second.relative_path
    );

    thread::sleep(WATCH_DEBOUNCE + Duration::from_millis(250));
    let events = harness.listener.take();
    assert_eq!(
        count_matches(&events, |event| matches!(
            event,
            CoreEvent::HistoryChanged {
                added: 1,
                removed: 1,
                ..
            }
        )),
        1,
        "expected single HistoryChanged(added=1, removed=1), got {events:?}"
    );
    assert_eq!(
        count_matches(&events, |event| matches!(
            event,
            CoreEvent::HistoryChanged { .. }
        )),
        1,
        "watcher must not emit duplicate events after promote: {events:?}"
    );

    // Pinned and manual clips are skipped cleanly without emitting events.
    let skipped_pinned = harness
        .engine
        .promote_history_clip(pinned.to_relative_path.clone())
        .expect("skip pinned");
    assert_eq!(
        skipped_pinned,
        PromoteClipOutcome::Skipped {
            relative_path: pinned.to_relative_path,
            reason: PromoteSkipReason::Pinned,
        }
    );

    let manual_rel = "history/2023-11-14/manual_drop.txt";
    atomic_write(&harness.folder.root().join(manual_rel), b"manual content")
        .expect("write manual file");
    harness.engine.reconcile().expect("reconcile manual");
    harness.listener.take();

    let skipped_manual = harness
        .engine
        .promote_history_clip(manual_rel.into())
        .expect("skip manual");
    assert_eq!(
        skipped_manual,
        PromoteClipOutcome::Skipped {
            relative_path: manual_rel.to_owned(),
            reason: PromoteSkipReason::NonStandardFilename,
        }
    );
    assert!(harness.listener.take().is_empty());

    // Missing and invalid paths return expected CoreError variants.
    assert!(matches!(
        harness
            .engine
            .promote_history_clip("history/2023-11-14/000000000_deadbeef.txt".into()),
        Err(CoreError::NotFound { .. })
    ));
    assert!(matches!(
        harness
            .engine
            .promote_history_clip("history/../pinned/secret.txt".into()),
        Err(CoreError::InvalidPath { .. })
    ));
}

#[test]
fn import_external_batch_indexes_clips_runs_gc_imports_clipy_xml_and_suppresses_echo() {
    let harness = open_engine();

    // Configure max_items = 2 so post-import GC prunes excess history clips while sparing pinned.
    let mut snapshot = harness.engine.config().expect("load config");
    snapshot.config.history.max_items = 2;
    snapshot.config.history.max_age_days = 0;
    harness
        .engine
        .update_config(snapshot.config)
        .expect("update config");

    // Seed one history clip and one pinned clip before batch import.
    let _ = harness
        .engine
        .write_text_clip(
            "existing history".into(),
            WriteClipOptions {
                created_at_ms: Some(BASE_MS),
                sidecar: SidecarOption::Disabled,
            },
        )
        .expect("seed existing history");
    let seed_pinned = harness
        .engine
        .write_text_clip(
            "existing pinned".into(),
            WriteClipOptions {
                created_at_ms: Some(BASE_MS + 1_000),
                sidecar: SidecarOption::Disabled,
            },
        )
        .expect("seed pinned");
    let ClipWriteOutcome::Written(seed_pinned) = seed_pinned else {
        panic!("expected Written");
    };
    let _ = harness
        .engine
        .pin_clip(seed_pinned.relative_path)
        .expect("pin seed clip");

    harness.listener.take();

    let clipy_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<folders>
  <folder>
    <title>常用模板</title>
    <snippets>
      <snippet>
        <title>缩进回复</title>
        <content>  你好，
  请查收附件。
  </content>
      </snippet>
      <snippet>
        <title>缩进回复</title>
        <content>另一段正文</content>
      </snippet>
    </snippets>
  </folder>
</folders>"#;

    let report = harness
        .engine
        .import_external_batch(ExternalImportRequest {
            clips: vec![
                // Duplicate of existing history -> deduplicated.
                ExternalImportClip {
                    zone: ClipZone::History,
                    payload: ExternalImportClipPayload::Text("existing history".into()),
                    created_at_ms: Some(BASE_MS + 5_000),
                    sidecar: SidecarOption::Disabled,
                },
                // Duplicate of existing pinned -> deduplicated.
                ExternalImportClip {
                    zone: ClipZone::History,
                    payload: ExternalImportClipPayload::Text("existing pinned".into()),
                    created_at_ms: Some(BASE_MS + 6_000),
                    sidecar: SidecarOption::Disabled,
                },
                // 3 new history clips with distinct timestamps (with existing 1 -> 4 total -> 2 pruned).
                ExternalImportClip {
                    zone: ClipZone::History,
                    payload: ExternalImportClipPayload::Text("oldest imported".into()),
                    created_at_ms: Some(BASE_MS + 2_000),
                    sidecar: SidecarOption::Disabled,
                },
                ExternalImportClip {
                    zone: ClipZone::History,
                    payload: ExternalImportClipPayload::Text("middle imported".into()),
                    created_at_ms: Some(BASE_MS + 3_000),
                    sidecar: SidecarOption::Enabled(ClipOrigin {
                        source_app: Some("org.p0deje.Maccy".into()),
                        source_app_name: Some("Maccy".into()),
                        device: None,
                    }),
                },
                ExternalImportClip {
                    zone: ClipZone::History,
                    payload: ExternalImportClipPayload::Text("newest imported".into()),
                    created_at_ms: Some(BASE_MS + 4_000),
                    sidecar: SidecarOption::Disabled,
                },
                // New pinned image clip (exempt from GC).
                ExternalImportClip {
                    zone: ClipZone::Pinned,
                    payload: ExternalImportClipPayload::Image(SAMPLE_PNG_A.to_vec()),
                    created_at_ms: Some(BASE_MS + 7_000),
                    sidecar: SidecarOption::Disabled,
                },
                // Invalid image -> skipped.
                ExternalImportClip {
                    zone: ClipZone::History,
                    payload: ExternalImportClipPayload::Image(b"corrupt".to_vec()),
                    created_at_ms: Some(BASE_MS + 8_000),
                    sidecar: SidecarOption::Disabled,
                },
            ],
            snippet_groups: Vec::new(),
            clipy_snippets_xml: Some(clipy_xml.into()),
        })
        .expect("import external batch");

    assert_eq!(report.history_clips_imported, 3);
    assert_eq!(report.pinned_clips_imported, 1);
    assert_eq!(report.clips_deduplicated, 2);
    assert_eq!(report.clips_skipped, 1);
    assert_eq!(report.history_clips_pruned_by_gc, 2);
    assert_eq!(report.snippet_groups_created, 1);
    assert_eq!(report.snippet_groups_merged, 0);
    assert_eq!(report.snippets_imported, 2);
    assert_eq!(report.snippets_deduplicated, 0);
    assert_eq!(report.snippets_skipped, 0);

    let overview = harness.engine.history_overview().expect("overview");
    assert_eq!(overview.total_history_count, 2);
    assert_eq!(overview.pinned.len(), 2);
    assert_eq!(overview.visible_history[0].preview_text, "newest imported");
    assert_eq!(overview.visible_history[1].preview_text, "middle imported");
    assert_eq!(
        overview.visible_history[1].source_app.as_deref(),
        Some("org.p0deje.Maccy")
    );
    assert_eq!(
        harness
            .engine
            .load_clip_image(overview.pinned[0].relative_path.clone())
            .expect("load pinned image"),
        SAMPLE_PNG_A
    );

    let groups = harness.engine.list_snippet_groups().expect("groups");
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].name, "常用模板");
    let snippets = harness.engine.list_snippets().expect("snippets");
    assert_eq!(snippets.len(), 2);
    assert!(snippets
        .iter()
        .any(|s| s.summary.title == "缩进回复" && s.body == "  你好，\n  请查收附件。\n  "));
    assert!(snippets
        .iter()
        .any(|s| s.summary.title == "缩进回复 (2)" && s.body == "另一段正文"));

    // Watcher suppresses echoes for engine-written clips and snippets.
    thread::sleep(WATCH_DEBOUNCE + Duration::from_millis(250));
    let events = harness.listener.take();
    assert!(events
        .iter()
        .any(|e| matches!(e, CoreEvent::PinnedChanged { added: 1, .. })));
    assert!(events
        .iter()
        .any(|e| matches!(e, CoreEvent::SnippetsChanged { added: 2, .. })));
    assert_eq!(
        count_matches(&events, |e| matches!(e, CoreEvent::SnippetsChanged { .. })),
        1,
        "watcher must not emit duplicate SnippetsChanged events: {events:?}"
    );

    // Malformed XML returns CoreError::InvalidInput without modifying state.
    let err = harness
        .engine
        .import_external_batch(ExternalImportRequest {
            clips: Vec::new(),
            snippet_groups: Vec::new(),
            clipy_snippets_xml: Some("<not-folders/>".into()),
        })
        .expect_err("malformed XML fails");
    assert!(matches!(err, CoreError::InvalidInput { .. }));
}

#[test]
fn request_reconcile_is_non_blocking_and_synchronous_reconcile_still_works() {
    let harness = open_engine();
    let _ = harness.listener.take();

    let rel_async = write_external_clip(&harness.folder, 1, "async reconcile clip");
    let start = Instant::now();
    harness.engine.request_reconcile();
    assert!(
        start.elapsed() < Duration::from_millis(50),
        "request_reconcile must return immediately"
    );

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let found = harness
            .engine
            .search("async reconcile".into(), SearchScope::ClipsOnly, 10)
            .expect("search");
        if found.clips.len() == 1 {
            assert_eq!(found.clips[0].relative_path, rel_async);
            break;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for background request_reconcile to index clip"
        );
        thread::sleep(Duration::from_millis(20));
    }

    let events = harness.listener.take();
    assert!(events.iter().any(is_history_added));

    // Synchronous reconcile() remains intact for CLI and direct tests.
    let rel_sync = write_external_clip(&harness.folder, 2, "manual foreground check");
    harness.engine.reconcile().expect("sync reconcile");
    let found_sync = harness
        .engine
        .search("manual foreground".into(), SearchScope::ClipsOnly, 10)
        .expect("search sync");
    assert_eq!(found_sync.clips.len(), 1);
    assert_eq!(found_sync.clips[0].relative_path, rel_sync);
}

#[test]
fn chunked_external_import_session_dedups_and_reconciles_once_on_finish() {
    let harness = open_engine();
    let mut snapshot = harness.engine.config().expect("load config");
    snapshot.config.history.max_items = 2;
    snapshot.config.history.max_age_days = 0;
    harness
        .engine
        .update_config(snapshot.config)
        .expect("update config");

    harness.listener.take();

    let session = harness
        .engine
        .begin_external_import()
        .expect("begin external import");

    session
        .import_chunk(ExternalImportRequest {
            clips: vec![
                ExternalImportClip {
                    zone: ClipZone::History,
                    payload: ExternalImportClipPayload::Text("chunk-alpha".into()),
                    created_at_ms: Some(BASE_MS + 1_000),
                    sidecar: SidecarOption::Disabled,
                },
                ExternalImportClip {
                    zone: ClipZone::History,
                    payload: ExternalImportClipPayload::Text("chunk-beta".into()),
                    created_at_ms: Some(BASE_MS + 2_000),
                    sidecar: SidecarOption::Disabled,
                },
            ],
            snippet_groups: vec![ExternalImportSnippetGroup {
                name: "Chunked".into(),
                order: Some(1),
                enabled: true,
                snippets: vec![ExternalImportSnippet {
                    title: "One".into(),
                    body: "body-1".into(),
                    order: Some(1),
                    enabled: true,
                }],
            }],
            clipy_snippets_xml: None,
        })
        .expect("chunk 1");

    // No zone-change events and no Local Cache updates occur until finish().
    assert!(harness.listener.take().is_empty());
    assert_eq!(harness.engine.stats().expect("stats").history_count, 0);

    session
        .import_chunk(ExternalImportRequest {
            clips: vec![
                // Duplicate of chunk 1 -> deduplicated across chunks.
                ExternalImportClip {
                    zone: ClipZone::History,
                    payload: ExternalImportClipPayload::Text("chunk-alpha".into()),
                    created_at_ms: Some(BASE_MS + 3_000),
                    sidecar: SidecarOption::Disabled,
                },
                ExternalImportClip {
                    zone: ClipZone::History,
                    payload: ExternalImportClipPayload::Text("chunk-gamma".into()),
                    created_at_ms: Some(BASE_MS + 4_000),
                    sidecar: SidecarOption::Disabled,
                },
                ExternalImportClip {
                    zone: ClipZone::Pinned,
                    payload: ExternalImportClipPayload::Image(SAMPLE_PNG_A.to_vec()),
                    created_at_ms: Some(BASE_MS + 5_000),
                    sidecar: SidecarOption::Disabled,
                },
            ],
            snippet_groups: vec![ExternalImportSnippetGroup {
                name: "Chunked".into(),
                order: Some(2),
                enabled: true,
                snippets: vec![ExternalImportSnippet {
                    title: "Two".into(),
                    body: "body-2".into(),
                    order: Some(2),
                    enabled: true,
                }],
            }],
            clipy_snippets_xml: None,
        })
        .expect("chunk 2");

    assert!(harness.listener.take().is_empty());

    let report = session.finish().expect("finish session");
    assert_eq!(report.history_clips_imported, 3);
    assert_eq!(report.pinned_clips_imported, 1);
    assert_eq!(report.clips_deduplicated, 1);
    assert_eq!(report.history_clips_pruned_by_gc, 1);
    assert_eq!(report.snippet_groups_created, 1);
    assert_eq!(report.snippet_groups_merged, 1);
    assert_eq!(report.snippets_imported, 2);

    let overview = harness.engine.history_overview().expect("overview");
    assert_eq!(overview.total_history_count, 2);
    assert_eq!(overview.pinned.len(), 1);

    // Wait past watcher debounce to ensure self-writes do not cause duplicate notifications.
    thread::sleep(WATCH_DEBOUNCE + Duration::from_millis(250));
    let events = harness.listener.take();
    assert_eq!(
        count_matches(&events, |e| matches!(
            e,
            CoreEvent::HistoryChanged { added, .. } if *added > 0
        )),
        1,
        "expected exactly one HistoryChanged add event: {events:?}"
    );
    assert_eq!(
        count_matches(&events, |e| matches!(e, CoreEvent::PinnedChanged { .. })),
        1,
        "expected exactly one PinnedChanged event: {events:?}"
    );
    assert_eq!(
        count_matches(&events, |e| matches!(e, CoreEvent::SnippetsChanged { .. })),
        1,
        "expected exactly one SnippetsChanged event: {events:?}"
    );

    // Calling import_chunk or finish after finish() fails with InvalidInput.
    assert!(matches!(
        session.import_chunk(ExternalImportRequest {
            clips: Vec::new(),
            snippet_groups: Vec::new(),
            clipy_snippets_xml: None,
        }),
        Err(CoreError::InvalidInput { .. })
    ));
    assert!(matches!(
        session.finish(),
        Err(CoreError::InvalidInput { .. })
    ));
}

#[test]
fn chunked_external_import_abort_reconciles_written_files_and_supports_retry() {
    let harness = open_engine();
    harness.listener.take();

    let session = harness
        .engine
        .begin_external_import()
        .expect("begin external import");
    session
        .import_chunk(ExternalImportRequest {
            clips: vec![ExternalImportClip {
                zone: ClipZone::History,
                payload: ExternalImportClipPayload::Text("persisted-chunk-1".into()),
                created_at_ms: Some(BASE_MS + 1_000),
                sidecar: SidecarOption::Disabled,
            }],
            snippet_groups: Vec::new(),
            clipy_snippets_xml: None,
        })
        .expect("chunk 1");

    let err = session
        .import_chunk(ExternalImportRequest {
            clips: Vec::new(),
            snippet_groups: Vec::new(),
            clipy_snippets_xml: Some("<broken-xml".into()),
        })
        .expect_err("chunk 2 fails");
    assert!(matches!(err, CoreError::InvalidInput { .. }));

    session.abort().expect("abort reconciles chunk 1");
    // Second abort() is a no-op.
    session.abort().expect("idempotent abort");

    let stats = harness.engine.stats().expect("stats after abort");
    assert_eq!(stats.history_count, 1);

    // Retrying the same clip in a fresh session deduplicates cleanly against disk/cache.
    let retry = harness
        .engine
        .begin_external_import()
        .expect("begin retry session");
    retry
        .import_chunk(ExternalImportRequest {
            clips: vec![
                ExternalImportClip {
                    zone: ClipZone::History,
                    payload: ExternalImportClipPayload::Text("persisted-chunk-1".into()),
                    created_at_ms: Some(BASE_MS + 1_000),
                    sidecar: SidecarOption::Disabled,
                },
                ExternalImportClip {
                    zone: ClipZone::History,
                    payload: ExternalImportClipPayload::Text("persisted-chunk-2".into()),
                    created_at_ms: Some(BASE_MS + 2_000),
                    sidecar: SidecarOption::Disabled,
                },
            ],
            snippet_groups: Vec::new(),
            clipy_snippets_xml: None,
        })
        .expect("retry chunk");
    let retry_report = retry.finish().expect("finish retry");
    assert_eq!(retry_report.history_clips_imported, 1);
    assert_eq!(retry_report.clips_deduplicated, 1);
}

#[test]
fn file_clip_lifecycle_via_core_engine() {
    let harness = open_engine();
    harness.listener.take();

    let ClipWriteOutcome::Written(first) = harness
        .engine
        .write_file_clip(
            vec!["/tmp/a.txt".into(), "/tmp/b.txt".into()],
            WriteClipOptions {
                created_at_ms: Some(BASE_MS),
                sidecar: SidecarOption::Disabled,
            },
        )
        .expect("write file clip")
    else {
        panic!("expected Written outcome");
    };
    assert_eq!(first.kind, foldclip_ffi::ClipKind::File);
    assert_eq!(
        harness
            .engine
            .load_clip_file_paths(first.relative_path.clone())
            .expect("load paths"),
        vec!["/tmp/a.txt".to_owned(), "/tmp/b.txt".to_owned()]
    );
    assert_eq!(count_matches(&harness.listener.take(), is_history_added), 1);

    // Duplicate ordered list updates timestamp and emits updated: 1.
    let ClipWriteOutcome::Written(dedup) = harness
        .engine
        .write_file_clip(
            vec!["/tmp/a.txt".into(), "/tmp/b.txt".into()],
            WriteClipOptions {
                created_at_ms: Some(BASE_MS + 1_000),
                sidecar: SidecarOption::Disabled,
            },
        )
        .expect("dedup write")
    else {
        panic!("expected Written outcome");
    };
    assert_eq!(dedup.replaced_paths, vec![first.relative_path.clone()]);
    assert_eq!(
        count_matches(&harness.listener.take(), |e| matches!(
            e,
            CoreEvent::HistoryChanged { updated: 1, .. }
        )),
        1
    );

    // Pinning a File Clip is rejected.
    let pin_err = harness
        .engine
        .pin_clip(first.relative_path.clone())
        .expect_err("pin file clip must fail");
    assert!(matches!(pin_err, CoreError::InvalidInput { .. }));

    // Search hits both file name and directory name.
    let search = harness
        .engine
        .search("tmp".into(), SearchScope::ClipsOnly, 20)
        .expect("search");
    assert_eq!(search.clips.len(), 1);
    assert_eq!(search.clips[0].file_count, Some(2));
    assert_eq!(
        search.clips[0].first_file_path.as_deref(),
        Some("/tmp/a.txt")
    );

    // Promote updates timestamp and emits HistoryChanged.
    let promoted = harness
        .engine
        .promote_history_clip(first.relative_path.clone())
        .expect("promote file clip");
    assert!(matches!(promoted, PromoteClipOutcome::Promoted(_)));
    assert_eq!(
        count_matches(&harness.listener.take(), |e| matches!(
            e,
            CoreEvent::HistoryChanged { updated: 1, .. }
        )),
        1
    );

    // Delete removes the entry and emits removed: 1.
    harness
        .engine
        .delete_clip(first.relative_path.clone())
        .expect("delete file clip");
    assert_eq!(
        count_matches(&harness.listener.take(), |e| matches!(
            e,
            CoreEvent::HistoryChanged { removed: 1, .. }
        )),
        1
    );
    assert!(matches!(
        harness.engine.load_clip_file_paths(first.relative_path),
        Err(CoreError::NotFound { .. })
    ));
}

#[test]
fn enabled_snippet_queries_filter_disabled_groups_and_items_while_full_lists_keep_all() {
    let harness = open_engine();

    let mixed = harness
        .engine
        .create_snippet_group(CreateSnippetGroupRequest {
            name: "Mixed".into(),
            order: Some(1),
            enabled: true,
        })
        .expect("create mixed group");
    let _active = harness
        .engine
        .create_snippet(CreateSnippetRequest {
            group_id: mixed.id.clone(),
            title: "Active".into(),
            body: "active body".into(),
            order: Some(1),
            enabled: true,
        })
        .expect("create active snippet");
    let _disabled = harness
        .engine
        .create_snippet(CreateSnippetRequest {
            group_id: mixed.id.clone(),
            title: "Disabled".into(),
            body: "disabled body".into(),
            order: Some(2),
            enabled: false,
        })
        .expect("create disabled snippet");

    let all_disabled = harness
        .engine
        .create_snippet_group(CreateSnippetGroupRequest {
            name: "AllDisabled".into(),
            order: Some(2),
            enabled: true,
        })
        .expect("create all-disabled group");
    let _hidden = harness
        .engine
        .create_snippet(CreateSnippetRequest {
            group_id: all_disabled.id.clone(),
            title: "Hidden".into(),
            body: "hidden body".into(),
            order: None,
            enabled: false,
        })
        .expect("create hidden snippet");

    let disabled_group = harness
        .engine
        .create_snippet_group(CreateSnippetGroupRequest {
            name: "DisabledGroup".into(),
            order: Some(3),
            enabled: false,
        })
        .expect("create disabled group");
    let _inherited_disabled = harness
        .engine
        .create_snippet(CreateSnippetRequest {
            group_id: disabled_group.id.clone(),
            title: "InDisabledGroup".into(),
            body: "inherited disabled".into(),
            order: None,
            enabled: true,
        })
        .expect("create snippet in disabled group");

    // Management APIs retain all groups and snippets.
    assert_eq!(
        harness
            .engine
            .list_snippet_groups()
            .expect("list all groups")
            .len(),
        3
    );
    assert_eq!(
        harness
            .engine
            .list_snippets()
            .expect("list all snippets")
            .len(),
        4
    );

    // Panel-facing enabled-only APIs hide disabled group & snippets and compute enabled counts.
    let enabled_groups = harness
        .engine
        .list_enabled_snippet_groups()
        .expect("list enabled groups");
    assert_eq!(
        enabled_groups
            .iter()
            .map(|g| (g.id.as_str(), g.snippet_count))
            .collect::<Vec<_>>(),
        vec![(mixed.id.as_str(), 1), (all_disabled.id.as_str(), 0)]
    );

    let enabled_summaries = harness
        .engine
        .list_enabled_snippet_summaries()
        .expect("list enabled summaries");
    assert_eq!(
        enabled_summaries
            .iter()
            .map(|s| s.title.as_str())
            .collect::<Vec<_>>(),
        vec!["Active"]
    );
}

#[test]
fn file_clip_unified_operations_and_gc_threshold_in_core_engine() {
    let harness = open_engine();
    let mut snapshot = harness.engine.config().expect("load config");
    snapshot.config.history.max_items = 5;
    snapshot.config.history.max_age_days = 0;
    harness
        .engine
        .update_config(snapshot.config)
        .expect("update config");

    for index in 0..foldclip_core::GC_ADDED_HISTORY_THRESHOLD {
        let outcome = harness
            .engine
            .write_file_clip(
                vec![format!("/tmp/gc-file-{index:02}.txt")],
                WriteClipOptions {
                    created_at_ms: Some(BASE_MS + i64::try_from(index).expect("idx") * 1_000),
                    sidecar: SidecarOption::Disabled,
                },
            )
            .expect("write file clip");
        assert!(matches!(outcome, ClipWriteOutcome::Written(_)));
    }

    let deadline = Instant::now() + Duration::from_secs(5);
    while harness.engine.stats().expect("stats").history_count > 5 {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for file clip GC"
        );
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        harness
            .engine
            .stats()
            .expect("stats after gc")
            .history_count,
        5
    );
}

#[test]
fn delete_and_dedup_replacement_suppress_watcher_feedback_events() {
    let harness = open_engine();
    harness.listener.take();

    let ClipWriteOutcome::Written(first) = harness
        .engine
        .write_text_clip(
            "dedup-suppress-target".into(),
            WriteClipOptions {
                created_at_ms: Some(BASE_MS),
                sidecar: SidecarOption::Enabled(ClipOrigin {
                    source_app: Some("com.example.App".into()),
                    source_app_name: Some("App".into()),
                    device: Some("Mac".into()),
                }),
            },
        )
        .expect("write first")
    else {
        panic!("expected Written");
    };
    harness.listener.take();

    // Rewriting identical content at a newer timestamp deletes `first` and its sidecar.
    let ClipWriteOutcome::Written(second) = harness
        .engine
        .write_text_clip(
            "dedup-suppress-target".into(),
            WriteClipOptions {
                created_at_ms: Some(BASE_MS + 86_400_000),
                sidecar: SidecarOption::Disabled,
            },
        )
        .expect("rewrite dedup")
    else {
        panic!("expected Written");
    };
    assert_eq!(second.replaced_paths, vec![first.relative_path]);
    assert_eq!(count_matches(&harness.listener.take(), is_history_added), 1);

    thread::sleep(WATCH_DEBOUNCE + Duration::from_millis(250));
    let trailing_after_dedup = harness.listener.take();
    assert!(
        trailing_after_dedup.is_empty(),
        "dedup replacement self-deletions must suppress watcher echo: {trailing_after_dedup:?}"
    );

    // Deleting `second` must also suppress watcher echo.
    harness
        .engine
        .delete_clip(second.relative_path)
        .expect("delete second");
    assert_eq!(
        count_matches(&harness.listener.take(), |e| matches!(
            e,
            CoreEvent::HistoryChanged { removed: 1, .. }
        )),
        1
    );
    thread::sleep(WATCH_DEBOUNCE + Duration::from_millis(250));
    let trailing_after_delete = harness.listener.take();
    assert!(
        trailing_after_delete.is_empty(),
        "delete_clip must suppress watcher echo: {trailing_after_delete:?}"
    );
}

#[test]
fn dropping_unfinished_external_import_session_returns_immediately_and_reconciles_async() {
    let harness = open_engine();
    harness.listener.take();

    let session = harness
        .engine
        .begin_external_import()
        .expect("begin external import");
    session
        .import_chunk(ExternalImportRequest {
            clips: vec![ExternalImportClip {
                zone: ClipZone::History,
                payload: ExternalImportClipPayload::Text("async drop reconcile".into()),
                created_at_ms: Some(BASE_MS + 1_000),
                sidecar: SidecarOption::Disabled,
            }],
            snippet_groups: Vec::new(),
            clipy_snippets_xml: None,
        })
        .expect("import chunk");

    let started = Instant::now();
    drop(session);
    assert!(started.elapsed() < Duration::from_millis(50));

    let deadline = Instant::now() + Duration::from_secs(5);
    while harness.engine.stats().expect("stats").history_count != 1 {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for background reconcile after Drop"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(unix)]
#[test]
fn external_import_finish_emits_reconcile_events_even_when_gc_fails() {
    use std::os::unix::fs::PermissionsExt;

    let harness = open_engine();
    let mut snapshot = harness.engine.config().expect("load config");
    snapshot.config.history.max_items = 1;
    snapshot.config.history.max_age_days = 0;
    harness
        .engine
        .update_config(snapshot.config)
        .expect("update config");
    harness.listener.take();

    let session = harness
        .engine
        .begin_external_import()
        .expect("begin external import");
    session
        .import_chunk(ExternalImportRequest {
            clips: vec![
                ExternalImportClip {
                    zone: ClipZone::History,
                    payload: ExternalImportClipPayload::Text("gc-fail-older".into()),
                    created_at_ms: Some(BASE_MS),
                    sidecar: SidecarOption::Disabled,
                },
                ExternalImportClip {
                    zone: ClipZone::History,
                    payload: ExternalImportClipPayload::Text("gc-fail-newer".into()),
                    created_at_ms: Some(BASE_MS + 86_400_000),
                    sidecar: SidecarOption::Disabled,
                },
            ],
            snippet_groups: Vec::new(),
            clipy_snippets_xml: None,
        })
        .expect("import chunk");

    let old_rel =
        history_relative_path(BASE_MS, &blake3_hex(b"gc-fail-older"), "txt").expect("old rel");
    let old_date_dir = harness
        .folder
        .root()
        .join(old_rel.parent().expect("date dir"));
    std::fs::set_permissions(&old_date_dir, std::fs::Permissions::from_mode(0o555))
        .expect("make old date dir read-only");

    let finish_result = session.finish();
    std::fs::set_permissions(&old_date_dir, std::fs::Permissions::from_mode(0o755))
        .expect("restore old date dir permissions");

    assert!(
        matches!(finish_result, Err(CoreError::Io { .. })),
        "expected GC permission failure, got {finish_result:?}"
    );
    let events = harness.listener.take();
    assert!(
        events.iter().any(|e| matches!(
            e,
            CoreEvent::HistoryChanged {
                added: 2,
                updated: 0,
                removed: 0
            }
        )),
        "reconcile event must still be emitted when GC fails: {events:?}"
    );
}
