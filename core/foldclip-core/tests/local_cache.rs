//! Integration tests for `foldclip_core::local_cache` reconciliation, pagination, and search.

mod common;

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use common::sample_png_bytes;
use foldclip_core::sidecar::{sidecar_path_for, write_sidecar};
use foldclip_core::{
    atomic_write, blake3_hex, create_snippet, create_snippet_group, delete_clip, delete_snippet,
    delete_snippet_group, load_clip_image, load_clip_text, pin_clip, update_snippet,
    update_snippet_group, write_image_history_clip, write_text_history_clip, ClipKind, ClipOrigin,
    ClipWriteOutcome, ClipZone, CreateSnippetGroupRequest, CreateSnippetRequest, DisplayConfig,
    FoldGroup, FoldclipError, LocalCache, OrderUpdate, ReconcileWarningKind, SearchOptions,
    SearchScope, SidecarMetadata, SidecarOption, SyncConfig, SyncFolder, UpdateSnippetGroupRequest,
    UpdateSnippetRequest, WriteClipOptions, INDEX_DB_FILE_NAME, LARGE_TEXT_INDEX_THRESHOLD_BYTES,
    MAX_LARGE_TEXT_INDEX_BYTES, UNCATEGORIZED_GROUP_ID,
};
use tempfile::TempDir;

const BASE_TS_MS: i64 = 1_797_299_580_000;

fn setup_env() -> (TempDir, SyncFolder, TempDir, LocalCache, SyncConfig) {
    let sync_temp = TempDir::new().expect("create sync temp dir");
    let cache_temp = TempDir::new().expect("create cache temp dir");
    let folder = SyncFolder::init(sync_temp.path()).expect("init sync folder");
    let cache = LocalCache::open(&folder, cache_temp.path()).expect("open local cache");
    (sync_temp, folder, cache_temp, cache, SyncConfig::default())
}

fn write_history_text(
    folder: &SyncFolder,
    config: &SyncConfig,
    text: &str,
    created_at_ms: i64,
    sidecar: SidecarOption,
) -> String {
    let opts = WriteClipOptions {
        created_at_ms: Some(created_at_ms),
        sidecar,
    };
    match write_text_history_clip(folder, config, text, &opts).expect("write history clip") {
        ClipWriteOutcome::Written(w) => w.relative_path,
        ClipWriteOutcome::SkippedPinned {
            existing_relative_path,
            ..
        } => existing_relative_path,
    }
}

#[test]
fn open_rejects_cache_dir_inside_sync_folder() {
    let sync_temp = TempDir::new().expect("create sync temp dir");
    let folder = SyncFolder::init(sync_temp.path()).expect("init sync folder");

    let err_root = LocalCache::open(&folder, folder.root()).expect_err("reject sync root");
    assert!(matches!(err_root, FoldclipError::InvalidPath(_)));

    let nested_existing = folder.history_dir();
    let err_nested =
        LocalCache::open(&folder, nested_existing).expect_err("reject existing subdir");
    assert!(matches!(err_nested, FoldclipError::InvalidPath(_)));

    let nested_new = folder.root().join("nested/local_cache");
    let err_new = LocalCache::open(&folder, &nested_new).expect_err("reject new subdir");
    assert!(matches!(err_new, FoldclipError::InvalidPath(_)));
    assert!(!nested_new.exists());

    let inside_via_parent = folder.root().join("history/../cache_inside");
    let err_parent =
        LocalCache::open(&folder, &inside_via_parent).expect_err("reject normalized inside");
    assert!(matches!(err_parent, FoldclipError::InvalidPath(_)));

    let outside_cache = TempDir::new().expect("create outside cache dir");
    let _ok = LocalCache::open(&folder, outside_cache.path()).expect("allow outside cache");
    assert!(!folder.root().join(INDEX_DB_FILE_NAME).exists());
}

#[test]
fn incremental_reconcile_handles_add_update_sidecar_and_delete() {
    let (_sync_temp, folder, _cache_temp, mut cache, config) = setup_env();

    let clip1_rel = write_history_text(
        &folder,
        &config,
        "first clip content",
        BASE_TS_MS,
        SidecarOption::Disabled,
    );
    let clip2_rel = write_history_text(
        &folder,
        &config,
        "second clip content",
        BASE_TS_MS + 1000,
        SidecarOption::Enabled(ClipOrigin {
            source_app: Some("com.apple.Terminal".to_owned()),
            source_app_name: Some("Terminal".to_owned()),
            device: Some("MacBook".to_owned()),
        }),
    );

    let group = create_snippet_group(
        &folder,
        &CreateSnippetGroupRequest {
            name: "Dev Commands".to_owned(),
            order: Some(1),
            enabled: true,
        },
    )
    .expect("create snippet group");
    let snippet = create_snippet(
        &folder,
        &CreateSnippetRequest::new(&group.id, "Git Status", "git status -sb"),
    )
    .expect("create snippet");

    let report1 = cache
        .reconcile(&folder, &config)
        .expect("initial reconcile");
    assert_eq!(report1.clips_added, 2);
    assert_eq!(report1.clips_updated, 0);
    assert_eq!(report1.clips_removed, 0);
    assert_eq!(report1.snippets_added, 1);
    assert_eq!(report1.snippets_removed, 0);

    // No-op reconcile skips all unchanged files.
    let report2 = cache.reconcile(&folder, &config).expect("noop reconcile");
    assert_eq!(report2.clips_added, 0);
    assert_eq!(report2.clips_updated, 0);
    assert_eq!(report2.clips_removed, 0);
    assert_eq!(report2.clips_unchanged, 2);
    assert_eq!(report2.snippets_added, 0);
    assert_eq!(report2.snippets_updated, 0);
    assert_eq!(report2.snippets_removed, 0);
    assert_eq!(report2.snippets_unchanged, 1);

    // Add a manual file, modify clip1 content (change size + mtime), and remove clip2's sidecar.
    let manual_rel = "history/manual_note.md";
    atomic_write(
        &folder.root().join(manual_rel),
        b"manual markdown note for testing",
    )
    .expect("write manual clip");
    atomic_write(
        &folder.root().join(&clip1_rel),
        b"first clip content updated with extra text",
    )
    .expect("modify clip1");
    let clip2_sidecar =
        sidecar_path_for(&folder.root().join(&clip2_rel)).expect("derive clip2 sidecar");
    fs::remove_file(&clip2_sidecar).expect("remove clip2 sidecar");

    // Also update snippet body and add a second snippet.
    let _updated_snip = update_snippet(
        &folder,
        &snippet.summary.relative_path,
        &UpdateSnippetRequest {
            body: Some("git status --short --branch".to_owned()),
            ..UpdateSnippetRequest::new()
        },
    )
    .expect("update snippet");
    let snippet2 = create_snippet(
        &folder,
        &CreateSnippetRequest::new(&group.id, "Docker PS", "docker ps -a"),
    )
    .expect("create snippet2");

    let report3 = cache.reconcile(&folder, &config).expect("diff reconcile");
    assert_eq!(report3.clips_added, 1);
    assert_eq!(report3.clips_updated, 2);
    assert_eq!(report3.clips_removed, 0);
    assert_eq!(report3.clips_unchanged, 0);
    assert_eq!(report3.snippets_added, 1);
    assert_eq!(report3.snippets_updated, 1);
    assert_eq!(report3.snippets_removed, 0);

    // Attach a new sidecar to clip1, disable group via _folder.toml, and delete manual_rel + snippet2.
    write_sidecar(
        &folder.root().join(&clip1_rel),
        &SidecarMetadata {
            schema: SidecarMetadata::CURRENT_SCHEMA,
            created_at_ms: BASE_TS_MS,
            source_app: Some("com.microsoft.VSCode".to_owned()),
            source_app_name: Some("VS Code".to_owned()),
            device: Some("Studio".to_owned()),
        },
    )
    .expect("write clip1 sidecar");
    fs::remove_file(folder.root().join(manual_rel)).expect("delete manual clip");
    delete_snippet(&folder, &snippet2.summary.relative_path).expect("delete snippet2");
    update_snippet_group(
        &folder,
        &group.id,
        &UpdateSnippetGroupRequest {
            name: Some("Dev Renamed".to_owned()),
            order: OrderUpdate::Keep,
            enabled: Some(false),
        },
    )
    .expect("disable group");

    let report4 = cache
        .reconcile(&folder, &config)
        .expect("delete and meta reconcile");
    assert_eq!(report4.clips_added, 0);
    assert_eq!(report4.clips_updated, 1);
    assert_eq!(report4.clips_removed, 1);
    assert_eq!(report4.clips_unchanged, 1);
    assert_eq!(report4.snippets_removed, 1);

    // Disabled snippet should be excluded from search.
    let search_res = cache
        .search(
            "branch",
            SearchOptions::with_scope(SearchScope::ClipsAndSnippets),
        )
        .expect("search disabled snippet");
    assert!(search_res.snippets.is_empty());

    let loaded = load_clip_text(&folder, &config, &clip1_rel).expect("load updated clip1");
    assert_eq!(loaded, "first clip content updated with extra text");
}

#[test]
fn failed_files_are_not_tracked_as_indexed_and_conflict_folder_meta_triggers_warning() {
    let (_sync_temp, folder, _cache_temp, mut cache, config) = setup_env();

    let valid_rel = write_history_text(
        &folder,
        &config,
        "valid clip",
        BASE_TS_MS,
        SidecarOption::Disabled,
    );
    let invalid_rel = "history/bad_utf8.txt";
    fs::write(folder.root().join(invalid_rel), [0xff, 0xfe, 0xfd]).expect("write bad utf8");

    let report1 = cache
        .reconcile(&folder, &config)
        .expect("reconcile with invalid clip");
    assert_eq!(report1.clips_added, 1);
    assert_eq!(report1.warnings.len(), 1);
    assert_eq!(report1.warnings[0].kind, ReconcileWarningKind::InvalidUtf8);

    // Subsequent reconcile without fixing bad_utf8 must still report the warning and must NOT
    // count the failed file as clips_unchanged.
    let report2 = cache
        .reconcile(&folder, &config)
        .expect("second reconcile with invalid clip");
    assert_eq!(report2.clips_unchanged, 1);
    assert_eq!(report2.warnings.len(), 1);
    assert_eq!(report2.warnings[0].relative_path, invalid_rel);

    // Removing the unindexed broken file must not inflate clips_removed.
    fs::remove_file(folder.root().join(invalid_rel)).expect("remove bad utf8");
    let report3 = cache
        .reconcile(&folder, &config)
        .expect("reconcile after removing invalid clip");
    assert_eq!(report3.clips_removed, 0);
    assert_eq!(report3.clips_unchanged, 1);
    assert!(report3.warnings.is_empty());

    // Corrupting an existing indexed clip removes it from index and increments clips_removed.
    fs::write(folder.root().join(&valid_rel), [0xff, 0xfe]).expect("corrupt valid clip");
    let report4 = cache
        .reconcile(&folder, &config)
        .expect("reconcile after corrupting existing clip");
    assert_eq!(report4.clips_removed, 1);
    assert_eq!(report4.warnings.len(), 1);

    // Creating a _folder.sync-conflict-*.toml must trigger snippets_dirty and ConflictSnippet.
    let group = create_snippet_group(
        &folder,
        &CreateSnippetGroupRequest {
            name: "ConflictGroup".to_owned(),
            order: Some(1),
            enabled: true,
        },
    )
    .expect("create group");
    create_snippet(
        &folder,
        &CreateSnippetRequest::new(&group.id, "Cmd", "echo ok"),
    )
    .expect("create snippet");
    cache
        .reconcile(&folder, &config)
        .expect("baseline snippet reconcile");

    let conflict_meta = folder
        .root()
        .join(&group.id)
        .join("_folder.sync-conflict-20261215-120000-ABCDEFG.toml");
    fs::write(&conflict_meta, "schema = 1\nname = \"Conflict\"\n").expect("write conflict meta");

    let report5 = cache
        .reconcile(&folder, &config)
        .expect("reconcile conflict folder meta");
    assert!(report5
        .warnings
        .iter()
        .any(|w| w.kind == ReconcileWarningKind::ConflictSnippet));
}

#[test]
fn reconcile_1000_unchanged_clips_is_fast_and_skips_all() {
    let (_sync_temp, folder, _cache_temp, mut cache, config) = setup_env();

    let day_dir = folder.history_dir().join("2026-12-15");
    fs::create_dir_all(&day_dir).expect("create day dir");
    for idx in 0..1000usize {
        let content = format!("benchmark clip payload #{idx:04}");
        let hash = blake3_hex(content.as_bytes());
        let sec = idx / 1000;
        let ms = idx % 1000;
        let filename = format!("0100{sec:02}{ms:03}_{}.txt", &hash[..8]);
        fs::write(day_dir.join(filename), content.as_bytes()).expect("write bench clip");
    }

    let initial = cache
        .reconcile(&folder, &config)
        .expect("initial 1000 reconcile");
    assert_eq!(initial.clips_added, 1000);
    assert_eq!(initial.clips_removed, 0);

    let start = Instant::now();
    let noop = cache
        .reconcile(&folder, &config)
        .expect("noop 1000 reconcile");
    let elapsed = start.elapsed();

    assert_eq!(noop.clips_added, 0);
    assert_eq!(noop.clips_updated, 0);
    assert_eq!(noop.clips_removed, 0);
    assert_eq!(noop.clips_unchanged, 1000);
    assert!(
        elapsed < Duration::from_secs(2),
        "1000-file no-op reconcile took unexpectedly long: {elapsed:?}"
    );
}

#[test]
fn hidden_ancestor_sync_folder_works_while_ignoring_internal_dotfiles() {
    let temp = TempDir::new().expect("create temp dir");
    let hidden_root = temp.path().join(".config/foldclip");
    let cache_temp = TempDir::new().expect("create cache temp dir");

    let folder = SyncFolder::init(&hidden_root).expect("init hidden ancestor sync folder");
    let mut cache = LocalCache::open(&folder, cache_temp.path()).expect("open cache");
    let config = SyncConfig::default();

    let hist_rel = write_history_text(
        &folder,
        &config,
        "隐藏目录测试内容 hidden ancestor clip",
        BASE_TS_MS,
        SidecarOption::Disabled,
    );
    let to_pin = write_history_text(
        &folder,
        &config,
        "置顶条目内容 pinned secret",
        BASE_TS_MS + 1000,
        SidecarOption::Disabled,
    );
    pin_clip(&folder, &config, Path::new(&to_pin)).expect("pin clip");

    let group = create_snippet_group(
        &folder,
        &CreateSnippetGroupRequest {
            name: "常用".to_owned(),
            order: Some(1),
            enabled: true,
        },
    )
    .expect("create group");
    create_snippet(
        &folder,
        &CreateSnippetRequest::new(&group.id, "打招呼", "你好，这是隐藏祖先目录片段"),
    )
    .expect("create snippet");

    fs::write(folder.history_dir().join(".DS_Store"), b"junk").expect("write .DS_Store");
    fs::write(
        folder.history_dir().join(".foldclip-tmp-1234"),
        b"temp file",
    )
    .expect("write tmp file");

    let report = cache
        .reconcile(&folder, &config)
        .expect("reconcile under .config/foldclip");
    assert_eq!(report.clips_added, 2);
    assert_eq!(report.snippets_added, 1);

    let overview = cache
        .query_history_overview(&config.display)
        .expect("query overview");
    assert_eq!(overview.pinned.len(), 1);
    assert_eq!(overview.visible_history.len(), 1);
    assert_eq!(overview.visible_history[0].relative_path, hist_rel);

    let search = cache
        .search(
            "隐藏",
            SearchOptions::with_scope(SearchScope::ClipsAndSnippets),
        )
        .expect("search under hidden ancestor");
    assert_eq!(search.clips.len(), 1);
    assert_eq!(search.snippets.len(), 1);
}

#[test]
fn large_text_over_2mb_indexes_only_first_64kb_and_lazy_loads_full_text() {
    let (_sync_temp, folder, _cache_temp, mut cache, config) = setup_env();

    let head = "HEAD_NEEDLE_ALPHA ";
    let tail = " TAIL_NEEDLE_OMEGA";
    // Place a multi-byte char straddling 65536 bytes followed immediately by an ASCII marker
    // to ensure truncation freezes cleanly instead of skipping the char and appending ASCII.
    let mut payload = String::from(head);
    while payload.len() < MAX_LARGE_TEXT_INDEX_BYTES - 2 {
        payload.push('a');
    }
    payload.push('汉');
    payload.push_str("BOUNDARY_AFTER_CJK");
    while payload.len() <= (LARGE_TEXT_INDEX_THRESHOLD_BYTES as usize) + 1024 {
        payload.push_str(" filler_ascii_padding_0123456789 ");
    }
    payload.push_str(tail);

    let rel = write_history_text(
        &folder,
        &config,
        &payload,
        BASE_TS_MS,
        SidecarOption::Disabled,
    );

    let report = cache
        .reconcile(&folder, &config)
        .expect("reconcile large text");
    assert_eq!(report.clips_added, 1);
    assert!(report.warnings.is_empty());

    let overview = cache
        .query_history_overview(&config.display)
        .expect("query overview");
    assert_eq!(overview.visible_history.len(), 1);
    assert!(overview.visible_history[0].preview_text.len() <= 512);
    assert!(overview.visible_history[0].preview_text.starts_with(head));

    let head_hit = cache
        .search("HEAD_NEEDLE_ALPHA", SearchOptions::new())
        .expect("search head");
    assert_eq!(head_hit.clips.len(), 1);

    let boundary_hit = cache
        .search("BOUNDARY_AFTER_CJK", SearchOptions::new())
        .expect("search boundary");
    assert!(
        boundary_hit.clips.is_empty(),
        "ASCII right after a truncated multi-byte boundary must not be concatenated into FTS"
    );

    let tail_hit = cache
        .search("TAIL_NEEDLE_OMEGA", SearchOptions::new())
        .expect("search tail");
    assert!(
        tail_hit.clips.is_empty(),
        "text past 64 KiB in > 2 MiB clip must not be indexed"
    );

    let full = load_clip_text(&folder, &config, &rel).expect("lazy load full text");
    assert_eq!(full.len(), payload.len());
    assert!(full.ends_with(tail));

    let mut strict_config = config.clone();
    strict_config.history.max_text_size_mb = 1;
    let err_too_large =
        load_clip_text(&folder, &strict_config, &rel).expect_err("reject oversized lazy load");
    assert!(matches!(
        err_too_large,
        FoldclipError::PayloadTooLarge {
            kind: ClipKind::Text,
            ..
        }
    ));
}

#[test]
fn fold_group_pagination_and_pinned_separation() {
    let (_sync_temp, folder, _cache_temp, mut cache, config) = setup_env();

    for i in 0..2i64 {
        let rel = write_history_text(
            &folder,
            &config,
            &format!("pinned item {i}"),
            BASE_TS_MS + i * 1000,
            SidecarOption::Disabled,
        );
        pin_clip(&folder, &config, Path::new(&rel)).expect("pin clip");
    }

    for i in 0..25i64 {
        write_history_text(
            &folder,
            &config,
            &format!("history item #{i:02}"),
            BASE_TS_MS + 10_000 + i * 1000,
            SidecarOption::Disabled,
        );
    }

    cache.reconcile(&folder, &config).expect("reconcile");

    let overview = cache
        .query_history_overview(&config.display)
        .expect("overview");
    assert_eq!(overview.pinned.len(), 2);
    assert_eq!(overview.total_history_count, 25);
    assert_eq!(overview.visible_history.len(), 10);
    assert_eq!(overview.visible_history[0].preview_text, "history item #24");
    assert_eq!(overview.visible_history[9].preview_text, "history item #15");
    assert_eq!(
        overview.fold_groups,
        vec![
            FoldGroup {
                index: 0,
                start_rank: 11,
                end_rank: 20,
                count: 10,
            },
            FoldGroup {
                index: 1,
                start_rank: 21,
                end_rank: 25,
                count: 5,
            },
        ]
    );

    let group0 = cache
        .query_fold_group_clips(&config.display, 0)
        .expect("fold group 0");
    assert_eq!(group0.len(), 10);
    assert_eq!(group0[0].preview_text, "history item #14");
    assert_eq!(group0[9].preview_text, "history item #05");

    let group1 = cache
        .query_fold_group_clips(&config.display, 1)
        .expect("fold group 1");
    assert_eq!(group1.len(), 5);
    assert_eq!(group1[0].preview_text, "history item #04");
    assert_eq!(group1[4].preview_text, "history item #00");

    let out_of_range = cache
        .query_fold_group_clips(&config.display, 2)
        .expect("out of range fold group");
    assert!(out_of_range.is_empty());

    let custom = DisplayConfig {
        default_visible_history: 5,
        fold_group_size: 7,
    };
    let custom_overview = cache
        .query_history_overview(&custom)
        .expect("custom overview");
    assert_eq!(custom_overview.visible_history.len(), 5);
    assert_eq!(custom_overview.fold_groups.len(), 3);
    assert_eq!(custom_overview.fold_groups[0].start_rank, 6);
    assert_eq!(custom_overview.fold_groups[0].end_rank, 12);
    assert_eq!(custom_overview.fold_groups[2].start_rank, 20);
    assert_eq!(custom_overview.fold_groups[2].end_rank, 25);

    let invalid_display = DisplayConfig {
        default_visible_history: 10,
        fold_group_size: 0,
    };
    assert!(matches!(
        cache.query_history_overview(&invalid_display),
        Err(FoldclipError::InvalidConfig(_))
    ));
}

#[test]
fn hybrid_cjk_and_english_search_covers_short_long_mixed_and_snippets() {
    let (_sync_temp, folder, _cache_temp, mut cache, config) = setup_env();

    write_history_text(
        &folder,
        &config,
        "Rust FTS5 中英文搜索 100% pass_check",
        BASE_TS_MS,
        SidecarOption::Enabled(ClipOrigin {
            source_app: Some("com.apple.Terminal".to_owned()),
            source_app_name: Some("iTerm2".to_owned()),
            device: Some("MacStudio".to_owned()),
        }),
    );
    write_history_text(
        &folder,
        &config,
        "使用 kubectl 查看 pod 日志",
        BASE_TS_MS + 1000,
        SidecarOption::Disabled,
    );
    let pinned_rel = write_history_text(
        &folder,
        &config,
        "密码 token 备忘",
        BASE_TS_MS + 2000,
        SidecarOption::Disabled,
    );
    pin_clip(&folder, &config, Path::new(&pinned_rel)).expect("pin clip");

    let group = create_snippet_group(
        &folder,
        &CreateSnippetGroupRequest {
            name: "运维命令".to_owned(),
            order: Some(1),
            enabled: true,
        },
    )
    .expect("create group");
    create_snippet(
        &folder,
        &CreateSnippetRequest::new(&group.id, "查看日志", "docker logs -f app"),
    )
    .expect("create snippet 1");
    create_snippet(
        &folder,
        &CreateSnippetRequest::new(&group.id, "其他命令", "systemctl restart nginx # 查看状态"),
    )
    .expect("create snippet 2");

    cache.reconcile(&folder, &config).expect("reconcile");

    let res_1cjk = cache
        .search("密", SearchOptions::new())
        .expect("1 CJK char");
    assert_eq!(res_1cjk.clips.len(), 1);
    assert_eq!(res_1cjk.clips[0].zone, ClipZone::Pinned);

    let res_2cjk = cache
        .search(
            "日志",
            SearchOptions::with_scope(SearchScope::ClipsAndSnippets),
        )
        .expect("2 CJK chars");
    assert_eq!(res_2cjk.clips.len(), 1);
    assert_eq!(res_2cjk.snippets.len(), 1);
    assert_eq!(res_2cjk.snippets[0].title, "查看日志");

    let res_2en = cache
        .search(
            "go",
            SearchOptions::with_scope(SearchScope::ClipsAndSnippets),
        )
        .expect("2 ASCII chars");
    assert!(res_2en.clips.is_empty());
    assert!(res_2en.snippets.is_empty());

    let res_2en_hit = cache
        .search("-f", SearchOptions::with_scope(SearchScope::SnippetsOnly))
        .expect("2 ASCII hit");
    assert_eq!(res_2en_hit.snippets.len(), 1);

    let res_3en = cache
        .search("kubectl", SearchOptions::new())
        .expect("3+ ASCII");
    assert_eq!(res_3en.clips.len(), 1);

    let res_3cjk = cache
        .search("中英文", SearchOptions::new())
        .expect("3+ CJK");
    assert_eq!(res_3cjk.clips.len(), 1);

    let res_mixed = cache
        .search("FTS5 搜 100% pass_check", SearchOptions::new())
        .expect("mixed terms");
    assert_eq!(res_mixed.clips.len(), 1);

    let res_origin = cache
        .search("iTerm2", SearchOptions::new())
        .expect("search source_app_name");
    assert_eq!(res_origin.clips.len(), 1);

    let res_title_rank = cache
        .search("查看", SearchOptions::with_scope(SearchScope::SnippetsOnly))
        .expect("title priority");
    assert_eq!(res_title_rank.snippets.len(), 2);
    assert_eq!(res_title_rank.snippets[0].title, "查看日志");

    let empty = cache
        .search("   ", SearchOptions::new())
        .expect("empty query");
    assert!(empty.clips.is_empty());
    assert!(empty.snippets.is_empty());

    let stats = cache.stats().expect("stats");
    assert_eq!(stats.history_count, 2);
    assert_eq!(stats.pinned_count, 1);
    assert_eq!(stats.snippet_group_count, 1);
    assert_eq!(stats.snippet_count, 2);
    assert!(stats.total_bytes > 0);
    cache.trim_memory().expect("trim memory");
}

#[test]
fn reconcile_tracks_empty_group_creation_and_deletion() {
    let (_sync_temp, folder, _cache_temp, mut cache, config) = setup_env();
    let group = create_snippet_group(&folder, &CreateSnippetGroupRequest::new("Empty"))
        .expect("create empty group");

    cache.reconcile(&folder, &config).expect("reconcile create");
    assert_eq!(
        cache
            .stats()
            .expect("stats after create")
            .snippet_group_count,
        1,
        "a newly created empty group directory must enter the cache"
    );

    delete_snippet_group(&folder, &group.id).expect("delete group");
    cache.reconcile(&folder, &config).expect("reconcile delete");
    assert_eq!(
        cache
            .stats()
            .expect("stats after delete")
            .snippet_group_count,
        0,
        "deleting an empty group must prune its cache row"
    );
}

#[test]
fn load_clip_image_returns_bytes_and_validates_kind_extension_and_size() {
    let (_sync_temp, folder, _cache_temp, _cache, config) = setup_env();
    let png = sample_png_bytes(64, 48);
    let outcome = write_image_history_clip(
        &folder,
        &config,
        &png,
        &WriteClipOptions {
            created_at_ms: Some(BASE_TS_MS),
            sidecar: SidecarOption::Disabled,
        },
    )
    .expect("write image clip");
    let ClipWriteOutcome::Written(image) = outcome else {
        panic!("expected Written image clip");
    };

    assert_eq!(
        load_clip_image(&folder, &config, &image.relative_path).expect("load image"),
        png
    );

    let mut strict_config = config.clone();
    strict_config.history.max_image_size_mb = 1;
    let mut oversized = png.clone();
    oversized.resize(1024 * 1024 + 1, 0);
    fs::write(folder.root().join(&image.relative_path), &oversized).expect("write oversized png");
    let err = load_clip_image(&folder, &strict_config, &image.relative_path)
        .expect_err("reject oversized image");
    assert!(matches!(
        err,
        FoldclipError::PayloadTooLarge {
            kind: ClipKind::Image,
            byte_size,
            max_bytes,
        } if byte_size == 1024 * 1024 + 1 && max_bytes == 1024 * 1024
    ));

    fs::write(folder.root().join(&image.relative_path), &png).expect("restore png");
    let mismatch = "history/2026-12-15/mismatch.jpg";
    fs::write(folder.root().join(mismatch), &png).expect("write mismatched image");
    assert!(matches!(
        load_clip_image(&folder, &config, mismatch),
        Err(FoldclipError::InvalidImage(_))
    ));

    let text_rel = write_history_text(
        &folder,
        &config,
        "plain text",
        BASE_TS_MS + 1000,
        SidecarOption::Disabled,
    );
    assert!(matches!(
        load_clip_image(&folder, &config, &text_rel),
        Err(FoldclipError::InvalidPath(_))
    ));
    assert!(matches!(
        load_clip_image(&folder, &config, "history/2026-12-15/missing.png"),
        Err(FoldclipError::NotFound(_))
    ));
}

#[test]
fn delete_clip_persists_removal_on_next_reconcile() {
    let (_sync_temp, folder, _cache_temp, mut cache, config) = setup_env();
    let text_rel = write_history_text(
        &folder,
        &config,
        "delete me from cache",
        BASE_TS_MS,
        SidecarOption::Disabled,
    );
    cache.reconcile(&folder, &config).expect("reconcile");

    delete_clip(&folder, Path::new(&text_rel)).expect("delete clip");
    let report = cache.reconcile(&folder, &config).expect("reconcile delete");
    assert_eq!(report.clips_removed, 1);
    assert_eq!(cache.stats().expect("stats").history_count, 0);
}

#[test]
fn reconcile_never_renames_snippet_files_to_match_their_title_alias() {
    let (_sync_temp, folder, _cache_temp, mut cache, config) = setup_env();
    let rel = "snippets/查询.md";
    fs::write(
        folder.root().join(rel),
        "---\ntitle: 查询并优化\n---\nbody\n",
    )
    .expect("write snippet");

    let report = cache.reconcile(&folder, &config).expect("reconcile");
    assert_eq!(report.snippets_added, 1);
    assert!(folder.root().join(rel).is_file());
    assert!(!folder.root().join("snippets/查询并优化.md").exists());

    fs::write(
        folder.root().join(rel),
        "---\ntitle: 查询并优化\n---\nedited\n",
    )
    .expect("edit snippet");
    let report = cache.reconcile(&folder, &config).expect("reconcile edit");
    assert_eq!(report.snippets_updated, 1);
    assert!(folder.root().join(rel).is_file());
    assert!(!folder.root().join("snippets/查询并优化.md").exists());
}

#[test]
fn reconcile_succeeds_and_clears_cache_when_snippets_dir_is_missing() {
    let (_sync_temp, folder, _cache_temp, mut cache, config) = setup_env();
    let group = create_snippet_group(&folder, &CreateSnippetGroupRequest::new("Work"))
        .expect("create group");
    let _snippet = create_snippet(
        &folder,
        &CreateSnippetRequest {
            group_id: group.id,
            title: "Greeting".to_owned(),
            body: "hello".to_owned(),
            order: None,
            enabled: true,
        },
    )
    .expect("create snippet");

    cache
        .reconcile(&folder, &config)
        .expect("initial reconcile");
    assert_eq!(cache.stats().expect("stats").snippet_group_count, 1);
    assert_eq!(cache.stats().expect("stats").snippet_count, 1);

    fs::remove_dir_all(folder.snippets_dir()).expect("remove snippets dir");

    let report = cache
        .reconcile(&folder, &config)
        .expect("reconcile with missing snippets dir must succeed");
    assert_eq!(report.snippets_removed, 1);
    assert_eq!(
        cache
            .stats()
            .expect("stats after removal")
            .snippet_group_count,
        0
    );
    assert_eq!(cache.stats().expect("stats after removal").snippet_count, 0);
    assert!(cache
        .query_enabled_snippet_groups()
        .expect("query enabled groups")
        .is_empty());
    assert!(cache
        .query_enabled_snippet_summaries()
        .expect("query enabled summaries")
        .is_empty());

    // Subsequent reconcile with snippets/ still missing stays clean.
    let second = cache
        .reconcile(&folder, &config)
        .expect("second reconcile with missing snippets dir");
    assert_eq!(second.snippets_removed, 0);
}

#[test]
fn query_enabled_snippets_filters_disabled_groups_and_items_and_counts_accurately() {
    let (_sync_temp, folder, _cache_temp, mut cache, config) = setup_env();

    let mixed_group = create_snippet_group(&folder, &CreateSnippetGroupRequest::new("Mixed"))
        .expect("create mixed group");
    let _enabled_in_mixed = create_snippet(
        &folder,
        &CreateSnippetRequest {
            group_id: mixed_group.id.clone(),
            title: "Active".to_owned(),
            body: "active body".to_owned(),
            order: Some(1),
            enabled: true,
        },
    )
    .expect("create active");
    let _disabled_in_mixed = create_snippet(
        &folder,
        &CreateSnippetRequest {
            group_id: mixed_group.id.clone(),
            title: "Muted".to_owned(),
            body: "muted body".to_owned(),
            order: Some(2),
            enabled: false,
        },
    )
    .expect("create muted");

    let empty_enabled_group =
        create_snippet_group(&folder, &CreateSnippetGroupRequest::new("AllMuted"))
            .expect("create all-muted group");
    let _only_disabled = create_snippet(
        &folder,
        &CreateSnippetRequest {
            group_id: empty_enabled_group.id.clone(),
            title: "Hidden".to_owned(),
            body: "hidden body".to_owned(),
            order: None,
            enabled: false,
        },
    )
    .expect("create hidden");

    let disabled_group = create_snippet_group(
        &folder,
        &CreateSnippetGroupRequest {
            name: "DisabledGroup".to_owned(),
            order: None,
            enabled: false,
        },
    )
    .expect("create disabled group");
    let _child_of_disabled = create_snippet(
        &folder,
        &CreateSnippetRequest {
            group_id: disabled_group.id.clone(),
            title: "ChildOfDisabled".to_owned(),
            body: "body".to_owned(),
            order: None,
            enabled: true,
        },
    )
    .expect("create child of disabled group");

    cache.reconcile(&folder, &config).expect("reconcile");

    let enabled_groups = cache
        .query_enabled_snippet_groups()
        .expect("query enabled groups");
    assert_eq!(
        enabled_groups
            .iter()
            .map(|g| (g.id.as_str(), g.snippet_count))
            .collect::<Vec<_>>(),
        vec![
            (empty_enabled_group.id.as_str(), 0),
            (mixed_group.id.as_str(), 1),
        ]
    );

    let enabled_summaries = cache
        .query_enabled_snippet_summaries()
        .expect("query enabled summaries");
    assert_eq!(
        enabled_summaries
            .iter()
            .map(|s| s.title.as_str())
            .collect::<Vec<_>>(),
        vec!["Active"]
    );

    fs::write(folder.root().join("snippets/Loose.md"), "loose body").expect("write loose snippet");
    cache.reconcile(&folder, &config).expect("reconcile loose");
    let all_summaries = cache
        .query_snippet_summaries()
        .expect("query all summaries");
    assert_eq!(
        all_summaries
            .iter()
            .map(|s| (s.title.as_str(), s.enabled, s.group_id.as_str()))
            .collect::<Vec<_>>(),
        vec![
            ("Active", true, mixed_group.id.as_str()),
            ("Muted", false, mixed_group.id.as_str()),
            ("ChildOfDisabled", false, disabled_group.id.as_str()),
            ("Hidden", false, empty_enabled_group.id.as_str()),
            ("Loose", true, UNCATEGORIZED_GROUP_ID),
        ]
    );
}

#[test]
fn reconcile_remembers_skipped_snippet_fingerprint_until_file_changes() {
    let (_sync_temp, folder, _cache_temp, mut cache, config) = setup_env();

    let group = create_snippet_group(&folder, &CreateSnippetGroupRequest::new("Work"))
        .expect("create group");
    let _good = create_snippet(
        &folder,
        &CreateSnippetRequest::new(&group.id, "Good", "valid body"),
    )
    .expect("create good snippet");

    let bad_in_group = folder.snippets_dir().join(&group.dir_name).join("bad.md");
    let bad_in_root = folder.snippets_dir().join("root_bad.md");
    fs::write(&bad_in_group, [0xFF, 0xFE, 0xFD]).expect("write invalid utf8 snippet in group");
    fs::write(&bad_in_root, [0xFF, 0xFE, 0xFC]).expect("write invalid utf8 snippet in root");

    let first = cache.reconcile(&folder, &config).expect("first reconcile");
    assert_eq!(first.snippets_added, 1);
    assert_eq!(first.snippets_removed, 0);
    assert_eq!(
        first
            .warnings
            .iter()
            .filter(|w| w.kind == ReconcileWarningKind::InvalidSnippetMetadata)
            .count(),
        2
    );
    assert_eq!(cache.stats().expect("stats").snippet_count, 1);

    // Subsequent reconciles with unchanged invalid files must skip rescanning snippets/ completely.
    let second = cache.reconcile(&folder, &config).expect("second reconcile");
    assert_eq!(second.snippets_added, 0);
    assert_eq!(second.snippets_updated, 0);
    assert_eq!(second.snippets_removed, 0);
    assert_eq!(second.snippets_unchanged, 1);
    assert!(
        second.warnings.is_empty(),
        "skipped snippets must not emit repeat warnings when unchanged: {:?}",
        second.warnings
    );

    // Fixing one skipped file updates its mtime/size and triggers re-indexing cleanly.
    fs::write(&bad_in_group, b"repaired snippet body").expect("fix bad snippet");
    let third = cache.reconcile(&folder, &config).expect("third reconcile");
    assert_eq!(third.snippets_added, 1);
    assert_eq!(third.snippets_unchanged, 1);
    assert_eq!(third.warnings.len(), 1);
    assert_eq!(
        third.warnings[0].relative_path, "snippets/root_bad.md",
        "only the still-broken unchanged root file emits a warning during snippet rescan"
    );
    assert_eq!(cache.stats().expect("stats after fix").snippet_count, 2);
}
