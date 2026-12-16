//! Integration tests for local-only `File Clip` storage, search, deduplication,
//! reconcile isolation, unified GC, clearing, and cache rebuild.

mod common;

use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use common::sample_png_bytes;
use foldclip_core::{
    create_snippet, create_snippet_group, is_local_file_clip_path, pin_clip, unpin_clip,
    write_image_history_clip, write_text_history_clip, ClipKind, ClipOrigin, ClipWriteOutcome,
    CoreEvent, CoreEventListener, CreateSnippetGroupRequest, CreateSnippetRequest, DisplayConfig,
    FileWatcher, FoldclipError, LocalCache, SearchOptions, SearchScope, SidecarOption, SyncConfig,
    SyncFolder, WriteClipOptions, INDEX_DB_FILE_NAME, LOCAL_FILE_CLIP_PREFIX,
};
use tempfile::TempDir;

const BASE_TS_MS: i64 = 1_797_299_580_000;

#[derive(Default)]
struct RecordingListener {
    events: Mutex<Vec<CoreEvent>>,
}

impl CoreEventListener for RecordingListener {
    fn on_event(&self, event: CoreEvent) {
        self.events.lock().expect("listener lock").push(event);
    }
}

fn setup_env() -> (TempDir, SyncFolder, TempDir, LocalCache, SyncConfig) {
    let sync_temp = TempDir::new().expect("create sync temp dir");
    let cache_temp = TempDir::new().expect("create cache temp dir");
    let folder = SyncFolder::init(sync_temp.path()).expect("init sync folder");
    let cache = LocalCache::open(&folder, cache_temp.path()).expect("open local cache");
    (sync_temp, folder, cache_temp, cache, SyncConfig::default())
}

fn sync_folder_snapshot(folder: &SyncFolder) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
        for entry in fs::read_dir(dir).expect("read dir") {
            let entry = entry.expect("dir entry");
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let rel = path
                    .strip_prefix(root)
                    .expect("strip prefix")
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push(rel);
            }
        }
    }
    let mut files = Vec::new();
    walk(folder.root(), folder.root(), &mut files);
    files.sort();
    files
}

fn write_text_clip(
    folder: &SyncFolder,
    config: &SyncConfig,
    text: &str,
    created_at_ms: i64,
) -> String {
    match write_text_history_clip(
        folder,
        config,
        text,
        &WriteClipOptions {
            created_at_ms: Some(created_at_ms),
            sidecar: SidecarOption::Disabled,
        },
    )
    .expect("write text clip")
    {
        ClipWriteOutcome::Written(w) => w.relative_path,
        ClipWriteOutcome::SkippedPinned {
            existing_relative_path,
            ..
        } => existing_relative_path,
    }
}

#[test]
fn write_file_clip_stays_in_local_cache_dedups_and_orders_mixed_history() {
    let (_sync_temp, folder, _cache_temp, mut cache, config) = setup_env();
    let initial_sync_files = sync_folder_snapshot(&folder);

    let single = cache
        .write_file_clip(
            &["/Users/demo/Documents/report.pdf/".to_owned()],
            &WriteClipOptions {
                created_at_ms: Some(BASE_TS_MS),
                sidecar: SidecarOption::Enabled(ClipOrigin {
                    source_app: Some("com.apple.finder".to_owned()),
                    source_app_name: Some("Finder".to_owned()),
                    device: Some("Mac".to_owned()),
                }),
            },
        )
        .expect("write single file clip");
    assert_eq!(single.kind, ClipKind::File);
    assert!(is_local_file_clip_path(&single.relative_path));
    assert!(single.relative_path.starts_with(LOCAL_FILE_CLIP_PREFIX));
    assert!(single.replaced_paths.is_empty());
    assert_eq!(
        cache
            .load_file_clip_paths(&single.relative_path)
            .expect("load single paths"),
        vec!["/Users/demo/Documents/report.pdf"]
    );

    // Sync Folder stays untouched.
    assert_eq!(sync_folder_snapshot(&folder), initial_sync_files);

    // Multi-file preserves order and deduplicates duplicate items inside the batch.
    let multi = cache
        .write_file_clip(
            &[
                "/Users/demo/Pictures/photo.png".to_owned(),
                "/Users/demo/Music/track.mp3".to_owned(),
                "/Users/demo/Pictures/photo.png".to_owned(),
            ],
            &WriteClipOptions {
                created_at_ms: Some(BASE_TS_MS + 1_000),
                sidecar: SidecarOption::Disabled,
            },
        )
        .expect("write multi file clip");
    assert_eq!(
        cache
            .load_file_clip_paths(&multi.relative_path)
            .expect("load multi paths"),
        vec![
            "/Users/demo/Pictures/photo.png",
            "/Users/demo/Music/track.mp3",
        ]
    );

    // Reversed order produces a distinct entry (order-sensitive BLAKE3).
    let reversed = cache
        .write_file_clip(
            &[
                "/Users/demo/Music/track.mp3".to_owned(),
                "/Users/demo/Pictures/photo.png".to_owned(),
            ],
            &WriteClipOptions {
                created_at_ms: Some(BASE_TS_MS + 2_000),
                sidecar: SidecarOption::Disabled,
            },
        )
        .expect("write reversed file clip");
    assert_ne!(reversed.relative_path, multi.relative_path);

    // Re-writing the identical ordered list deduplicates and bumps timestamp to top.
    let dedup = cache
        .write_file_clip(
            &["/Users/demo/Documents/report.pdf".to_owned()],
            &WriteClipOptions {
                created_at_ms: Some(BASE_TS_MS + 5_000),
                sidecar: SidecarOption::Disabled,
            },
        )
        .expect("dedup single file clip");
    assert_eq!(dedup.relative_path, single.relative_path);
    assert_eq!(dedup.replaced_paths, vec![single.relative_path.clone()]);

    // Mix with text and image clips and check overview + Fold Group pagination.
    for i in 0..9 {
        let ts = BASE_TS_MS + 3_000 + i;
        write_text_clip(&folder, &config, &format!("text-clip-{i}"), ts);
    }
    write_image_history_clip(
        &folder,
        &config,
        &sample_png_bytes(4, 4),
        &WriteClipOptions {
            created_at_ms: Some(BASE_TS_MS + 4_000),
            sidecar: SidecarOption::Disabled,
        },
    )
    .expect("write image clip");
    cache.reconcile(&folder, &config).expect("reconcile");

    let display = DisplayConfig {
        default_visible_history: 10,
        fold_group_size: 10,
    };
    let overview = cache.query_history_overview(&display).expect("overview");
    assert_eq!(overview.total_history_count, 13);
    assert_eq!(overview.visible_history.len(), 10);
    assert_eq!(overview.visible_history[0].kind, ClipKind::File);
    assert_eq!(overview.visible_history[0].preview_text, "report.pdf");
    assert_eq!(overview.visible_history[0].file_count, Some(1));
    assert_eq!(
        overview.visible_history[0].first_file_path.as_deref(),
        Some("/Users/demo/Documents/report.pdf")
    );
    assert_eq!(overview.fold_groups.len(), 1);
    assert_eq!(overview.fold_groups[0].count, 3);

    let folded = cache
        .query_fold_group_clips(&display, 0)
        .expect("fold group");
    assert_eq!(folded.len(), 3);
    assert!(folded
        .iter()
        .any(|clip| clip.preview_text == "photo.png 等 2 个文件" && clip.file_count == Some(2)));
}

#[test]
fn file_clip_search_hits_filename_and_full_parent_path() {
    let (_sync_temp, _folder, _cache_temp, mut cache, _config) = setup_env();
    cache
        .write_file_clip(
            &["/Users/alice/Projects/foldclip-docs/architecture.md".to_owned()],
            &WriteClipOptions {
                created_at_ms: Some(BASE_TS_MS),
                sidecar: SidecarOption::Disabled,
            },
        )
        .expect("write file clip");

    let by_name = cache
        .search(
            "architecture",
            SearchOptions::with_scope(SearchScope::ClipsOnly),
        )
        .expect("search by name");
    assert_eq!(by_name.clips.len(), 1);
    assert_eq!(by_name.clips[0].kind, ClipKind::File);

    let by_dir = cache
        .search(
            "foldclip-docs",
            SearchOptions::with_scope(SearchScope::ClipsOnly),
        )
        .expect("search by directory");
    assert_eq!(by_dir.clips.len(), 1);

    // Short (< 3 chars) LIKE fallback also matches.
    let short_match = cache
        .search("md", SearchOptions::with_scope(SearchScope::ClipsOnly))
        .expect("short search");
    assert_eq!(short_match.clips.len(), 1);
}

#[test]
fn file_clip_rejects_pin_and_supports_delete_and_promote() {
    let (_sync_temp, folder, _cache_temp, mut cache, config) = setup_env();
    let written = cache
        .write_file_clip(
            &["/tmp/a.txt".to_owned()],
            &WriteClipOptions {
                created_at_ms: Some(BASE_TS_MS),
                sidecar: SidecarOption::Disabled,
            },
        )
        .expect("write file clip");

    let pin_err = pin_clip(&folder, &config, Path::new(&written.relative_path))
        .expect_err("pinning local file clip must fail");
    assert!(matches!(pin_err, FoldclipError::InvalidInput(_)));

    let unpin_err = unpin_clip(&folder, &config, Path::new(&written.relative_path))
        .expect_err("unpinning local file clip must fail");
    assert!(matches!(unpin_err, FoldclipError::InvalidInput(_)));
    assert!(fs::read_dir(folder.pinned_dir())
        .expect("read pinned dir")
        .next()
        .is_none());

    let promoted = cache
        .promote_local_file_clip(&written.relative_path, BASE_TS_MS + 10_000)
        .expect("promote file clip");
    assert!(matches!(
        promoted,
        foldclip_core::PromoteClipOutcome::Promoted(_)
    ));

    let overview = cache
        .query_history_overview(&config.display)
        .expect("overview after promote");
    assert_eq!(
        overview.visible_history[0].created_at_ms,
        BASE_TS_MS + 10_000
    );

    cache
        .delete_local_file_clip(&written.relative_path)
        .expect("delete file clip");
    let after_delete = cache
        .query_history_overview(&config.display)
        .expect("overview after delete");
    assert!(after_delete.visible_history.is_empty());
    assert!(matches!(
        cache.load_file_clip_paths(&written.relative_path),
        Err(FoldclipError::NotFound(_))
    ));
}

#[test]
fn sync_and_split_reconcile_preserve_local_file_clips() {
    let (_sync_temp, folder, cache_temp, mut cache, config) = setup_env();
    let file_clip = cache
        .write_file_clip(
            &["/Users/demo/keep-me.txt".to_owned()],
            &WriteClipOptions {
                created_at_ms: Some(BASE_TS_MS + 5_000),
                sidecar: SidecarOption::Disabled,
            },
        )
        .expect("write file clip");

    let synced_text = write_text_clip(&folder, &config, "synced text", BASE_TS_MS);
    let report = cache.reconcile(&folder, &config).expect("sync reconcile");
    assert_eq!(report.history_added, 1);
    assert_eq!(report.history_removed, 0);

    let overview = cache
        .query_history_overview(&config.display)
        .expect("overview after sync reconcile");
    assert_eq!(overview.total_history_count, 2);
    assert!(overview
        .visible_history
        .iter()
        .any(|c| c.relative_path == file_clip.relative_path));

    // Delete synced text on disk and run background watcher split reconcile.
    drop(cache);
    let cache = LocalCache::open(&folder, cache_temp.path()).expect("reopen cache");
    let listener = Arc::new(RecordingListener::default());
    let watcher = FileWatcher::start(folder.clone(), cache, listener).expect("start watcher");

    fs::remove_file(folder.root().join(&synced_text)).expect("remove synced file");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let count = {
            let guard = watcher.cache();
            let locked = guard.lock().expect("cache lock");
            locked
                .query_history_overview(&config.display)
                .expect("overview")
                .total_history_count
        };
        if count == 1 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for split reconcile"
        );
        thread::sleep(Duration::from_millis(50));
    }

    let remaining = {
        let guard = watcher.cache();
        let locked = guard.lock().expect("cache lock");
        locked
            .query_history_overview(&config.display)
            .expect("overview")
    };
    assert_eq!(remaining.visible_history.len(), 1);
    assert_eq!(
        remaining.visible_history[0].relative_path,
        file_clip.relative_path
    );

    watcher.stop();
}

#[test]
fn unified_gc_clear_history_and_cache_rebuild_remove_file_clips() {
    let (_sync_temp, folder, cache_temp, mut cache, mut config) = setup_env();
    let group = create_snippet_group(
        &folder,
        &CreateSnippetGroupRequest {
            name: "Work".to_owned(),
            order: Some(1),
            enabled: true,
        },
    )
    .expect("create snippet group");
    let _snippet = create_snippet(
        &folder,
        &CreateSnippetRequest::new(&group.id, "Greet", "hi"),
    )
    .expect("create snippet");

    let pinned_src = write_text_clip(&folder, &config, "keep pinned", BASE_TS_MS);
    let _pinned = pin_clip(&folder, &config, Path::new(&pinned_src)).expect("pin text");

    let old_file = cache
        .write_file_clip(
            &["/tmp/old.txt".to_owned()],
            &WriteClipOptions {
                created_at_ms: Some(BASE_TS_MS - 10 * 86_400_000),
                sidecar: SidecarOption::Disabled,
            },
        )
        .expect("old file clip");
    let middle_text = write_text_clip(&folder, &config, "middle text", BASE_TS_MS);
    let newest_file = cache
        .write_file_clip(
            &["/tmp/newest.txt".to_owned()],
            &WriteClipOptions {
                created_at_ms: Some(BASE_TS_MS + 1_000),
                sidecar: SidecarOption::Disabled,
            },
        )
        .expect("newest file clip");
    cache.reconcile(&folder, &config).expect("reconcile");

    // 1. max_age_days removes expired local file clip while keeping newer items.
    config.history.max_items = 0;
    config.history.max_age_days = 5;
    let gc_age = cache
        .run_gc_at(&folder, &config, BASE_TS_MS + 2_000)
        .expect("gc by age");
    assert_eq!(gc_age.clips_removed, 1);
    assert!(matches!(
        cache.load_file_clip_paths(&old_file.relative_path),
        Err(FoldclipError::NotFound(_))
    ));

    // 2. max_items = 1 keeps only newest_file and removes middle_text across unified timeline.
    config.history.max_items = 1;
    config.history.max_age_days = 0;
    let gc_count = cache
        .run_gc_at(&folder, &config, BASE_TS_MS + 2_000)
        .expect("gc by count");
    assert_eq!(gc_count.clips_removed, 1);
    assert!(!folder.root().join(&middle_text).exists());
    assert_eq!(
        cache
            .load_file_clip_paths(&newest_file.relative_path)
            .expect("newest still present"),
        vec!["/tmp/newest.txt"]
    );

    // 3. clear_history removes remaining local file clip, keeps pinned + snippets.
    let cleared = cache.clear_history(&folder).expect("clear history");
    assert_eq!(cleared.clips_removed, 1);
    let overview = cache
        .query_history_overview(&config.display)
        .expect("overview after clear");
    assert_eq!(overview.total_history_count, 0);
    assert_eq!(overview.pinned.len(), 1);
    assert_eq!(cache.stats().expect("stats").snippet_count, 1);

    // 4. Rebuilding Local Cache wipes local file clips.
    let rebuilt_target = cache
        .write_file_clip(
            &["/tmp/ephemeral.txt".to_owned()],
            &WriteClipOptions {
                created_at_ms: Some(BASE_TS_MS + 3_000),
                sidecar: SidecarOption::Disabled,
            },
        )
        .expect("write before rebuild");
    drop(cache);
    fs::remove_file(cache_temp.path().join(INDEX_DB_FILE_NAME)).expect("remove index.db");
    let mut rebuilt = LocalCache::open(&folder, cache_temp.path()).expect("reopen rebuilt cache");
    rebuilt
        .reconcile(&folder, &config)
        .expect("reconcile rebuilt");
    assert!(matches!(
        rebuilt.load_file_clip_paths(&rebuilt_target.relative_path),
        Err(FoldclipError::NotFound(_))
    ));
}
