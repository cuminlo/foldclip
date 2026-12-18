//! Integration tests for `foldclip_core::clip` path naming, deduplication, and pinning.

mod common;
#[path = "common/posix.rs"]
mod posix;

use std::fs;
use std::path::Path;

use common::sample_png_bytes;
use foldclip_core::sidecar::{read_sidecar, write_sidecar};
use foldclip_core::{
    atomic_write, blake3_hex, delete_clip, history_relative_path, parse_history_relative_path,
    parse_pinned_filename, parse_pinned_relative_path, pin_clip, pinned_relative_path,
    promote_history_clip, promote_history_clip_at, unpin_clip, write_image_history_clip,
    write_text_history_clip, ClipKind, ClipOrigin, ClipWriteOutcome, ClipZone, FoldclipError,
    PromoteClipOutcome, PromoteSkipReason, SidecarMetadata, SidecarOption, SyncConfig, SyncFolder,
    WriteClipOptions, HASH_PREFIX_LEN,
};
use posix::to_posix_path;
use tempfile::TempDir;

#[test]
fn utc_formatting_and_path_parsing_roundtrip() {
    // 2026-12-15T01:53:01.842Z from docs/storage-protocol.md
    let ts = 1_797_299_581_842;
    let (date, time) = foldclip_core::format_utc_date_and_time(ts).expect("format utc");
    assert_eq!(date, "2026-12-15");
    assert_eq!(time, "015301842");

    let hash = blake3_hex(b"hello");
    let rel = history_relative_path(ts, &hash, "txt").expect("build history path");
    assert_eq!(
        to_posix_path(&rel),
        format!("history/2026-12-15/015301842_{}.txt", &hash[..8])
    );

    let parsed = parse_history_relative_path(&rel).expect("parse history path");
    assert_eq!(parsed.created_at_ms, ts);
    assert_eq!(parsed.hash8, hash[..8]);
    assert_eq!(parsed.extension, "txt");

    let pinned = parse_pinned_filename(&format!("20261215T015301842Z_{}.txt", &hash[..8]))
        .expect("parse pinned filename");
    assert_eq!(pinned.created_at_ms, ts);
    assert_eq!(pinned.hash8, hash[..8]);

    assert!(
        parse_history_relative_path(Path::new("history/2026-02-29/000000000_a1b2c3d4.txt"))
            .is_none()
    );
    assert!(parse_history_relative_path(Path::new("history/2026-12-15/my_note.txt")).is_none());
    assert!(parse_history_relative_path(Path::new(
        "history/2026-12-15/015301842_a1b2c3d4.meta.toml"
    ))
    .is_none());
}

#[test]
fn write_text_history_clip_preserves_exact_utf8_bytes_without_bom() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let config = SyncConfig::default();

    let payload = "line1\r\nline2 with trailing space   \nemoji 🚀";
    let options = WriteClipOptions {
        created_at_ms: Some(1_797_299_581_842),
        sidecar: SidecarOption::Disabled,
    };

    let outcome =
        write_text_history_clip(&folder, &config, payload, &options).expect("write text clip");
    let ClipWriteOutcome::Written(written) = outcome else {
        panic!("expected Written outcome, got {outcome:?}");
    };

    assert_eq!(written.kind, ClipKind::Text);
    assert_eq!(written.sidecar_relative_path, None);
    assert!(written.replaced_paths.is_empty());

    let disk_bytes = fs::read(folder.root().join(&written.relative_path)).expect("read clip");
    assert_eq!(disk_bytes, payload.as_bytes());
    assert!(!disk_bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
    assert!(!folder
        .root()
        .join(format!(
            "{}.meta.toml",
            written.relative_path.trim_end_matches(".txt")
        ))
        .exists());
}

#[test]
fn write_image_history_clip_validates_format_and_dimensions() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let config = SyncConfig::default();
    let png = sample_png_bytes(1280, 720);

    let outcome = write_image_history_clip(
        &folder,
        &config,
        &png,
        &WriteClipOptions {
            created_at_ms: Some(1_797_299_581_842),
            sidecar: SidecarOption::Disabled,
        },
    )
    .expect("write png clip");

    let ClipWriteOutcome::Written(written) = outcome else {
        panic!("expected Written outcome");
    };
    assert_eq!(written.kind, ClipKind::Image);
    assert_eq!(written.image_width, Some(1280));
    assert_eq!(written.image_height, Some(720));
    assert!(written.relative_path.ends_with(".png"));
    assert_eq!(
        fs::read(folder.root().join(&written.relative_path)).expect("read png"),
        png
    );

    let err = write_image_history_clip(
        &folder,
        &config,
        b"fake image bytes",
        &WriteClipOptions::default(),
    )
    .expect_err("expected invalid image error");
    assert!(matches!(err, FoldclipError::InvalidImage(_)));
}

#[test]
fn rejects_payload_exceeding_configured_size_limits() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let mut config = SyncConfig::default();
    config.history.max_text_size_mb = 1;
    config.history.max_image_size_mb = 1;

    let oversized_text = "a".repeat((1024 * 1024) + 1);
    let text_err = write_text_history_clip(
        &folder,
        &config,
        &oversized_text,
        &WriteClipOptions::default(),
    )
    .expect_err("expected PayloadTooLarge for text");
    assert!(matches!(
        text_err,
        FoldclipError::PayloadTooLarge {
            kind: ClipKind::Text,
            ..
        }
    ));

    let mut oversized_png = sample_png_bytes(10, 10);
    oversized_png.resize((1024 * 1024) + 1, 0);
    let img_err = write_image_history_clip(
        &folder,
        &config,
        &oversized_png,
        &WriteClipOptions::default(),
    )
    .expect_err("expected PayloadTooLarge for image");
    assert!(matches!(
        img_err,
        FoldclipError::PayloadTooLarge {
            kind: ClipKind::Image,
            ..
        }
    ));
}

#[test]
fn sidecar_option_controls_meta_toml_persistence() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let config = SyncConfig::default();

    let empty_origin = write_text_history_clip(
        &folder,
        &config,
        "no metadata",
        &WriteClipOptions {
            created_at_ms: Some(1_797_299_581_000),
            sidecar: SidecarOption::Enabled(ClipOrigin::default()),
        },
    )
    .expect("write with empty origin");
    let ClipWriteOutcome::Written(first) = empty_origin else {
        panic!("expected Written");
    };
    assert_eq!(first.sidecar_relative_path, None);

    let with_origin = write_text_history_clip(
        &folder,
        &config,
        "with metadata",
        &WriteClipOptions {
            created_at_ms: Some(1_797_299_581_842),
            sidecar: SidecarOption::Enabled(ClipOrigin {
                source_app: Some("com.microsoft.VSCode".to_owned()),
                source_app_name: Some("Visual Studio Code".to_owned()),
                device: Some("MacBook-Pro".to_owned()),
            }),
        },
    )
    .expect("write with origin");
    let ClipWriteOutcome::Written(second) = with_origin else {
        panic!("expected Written");
    };

    let sidecar_rel = second
        .sidecar_relative_path
        .as_deref()
        .expect("expected sidecar relative path");
    let meta = read_sidecar(&folder.root().join(sidecar_rel)).expect("read sidecar");
    assert_eq!(meta.schema, SidecarMetadata::CURRENT_SCHEMA);
    assert_eq!(meta.created_at_ms, 1_797_299_581_842);
    assert_eq!(meta.source_app.as_deref(), Some("com.microsoft.VSCode"));
    assert_eq!(meta.source_app_name.as_deref(), Some("Visual Studio Code"));
    assert_eq!(meta.device.as_deref(), Some("MacBook-Pro"));
}

#[test]
fn skips_history_write_when_matching_hash_exists_in_pinned_even_under_dot_ancestor() {
    let temp = TempDir::new().expect("create temp dir");
    // Verify dot-prefixed ancestor directory (e.g. ~/.config/foldclip) does not break relative
    // path scanning.
    let root = temp.path().join(".config/foldclip");
    let folder = SyncFolder::init(&root).expect("init sync folder under .config");
    let config = SyncConfig::default();

    let text = "pinned secret snippet";
    let hash = blake3_hex(text.as_bytes());
    let pinned_name = format!("20261215T010000000Z_{}.txt", &hash[..8]);
    let pinned_path = folder.pinned_dir().join(&pinned_name);
    atomic_write(&pinned_path, text.as_bytes()).expect("seed pinned clip");

    let outcome = write_text_history_clip(
        &folder,
        &config,
        text,
        &WriteClipOptions {
            created_at_ms: Some(1_797_299_581_842),
            sidecar: SidecarOption::Disabled,
        },
    )
    .expect("attempt write duplicate of pinned");

    assert_eq!(
        outcome,
        ClipWriteOutcome::SkippedPinned {
            existing_relative_path: format!("pinned/{pinned_name}"),
            hash: hash.clone(),
        }
    );
    assert_eq!(
        fs::read(&pinned_path).expect("read pinned"),
        text.as_bytes()
    );
    let history_entries: Vec<_> = fs::read_dir(folder.history_dir())
        .expect("read history dir")
        .collect();
    assert!(history_entries.is_empty());

    // Also match manually dropped non-standard files inside pinned/.
    let manual_text = "manually pinned file";
    let manual_path = folder.pinned_dir().join("manual.txt");
    atomic_write(&manual_path, manual_text.as_bytes()).expect("seed manual pinned");
    let manual_outcome =
        write_text_history_clip(&folder, &config, manual_text, &WriteClipOptions::default())
            .expect("attempt write duplicate of manual pinned");
    assert!(matches!(
        manual_outcome,
        ClipWriteOutcome::SkippedPinned {
            existing_relative_path,
            ..
        } if existing_relative_path == "pinned/manual.txt"
    ));
}

#[test]
fn write_skips_duplicate_of_manual_pinned_clip_in_nested_directory() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let config = SyncConfig::default();

    // Manual drag-in below a subdirectory of `pinned/` is still indexed by scans,
    // so deduplication must find it too instead of writing a redundant History Clip.
    let text = "nested manual pinned content";
    let hash = blake3_hex(text.as_bytes());
    let nested_dir = folder.pinned_dir().join("sub");
    fs::create_dir_all(&nested_dir).expect("create nested pinned dir");
    atomic_write(&nested_dir.join("manual.txt"), text.as_bytes()).expect("seed nested pinned");

    let outcome = write_text_history_clip(&folder, &config, text, &WriteClipOptions::default())
        .expect("attempt write duplicate of nested pinned");

    assert_eq!(
        outcome,
        ClipWriteOutcome::SkippedPinned {
            existing_relative_path: "pinned/sub/manual.txt".to_owned(),
            hash,
        }
    );
    let history_entries: Vec<_> = fs::read_dir(folder.history_dir())
        .expect("read history dir")
        .collect();
    assert!(history_entries.is_empty());
}

#[test]
fn deduplicates_history_clip_write_new_first_then_remove_old_and_sidecar() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let config = SyncConfig::default();
    let content = "repeated clipboard entry";

    // Day 1: 2026-12-14T23:59:59.000Z
    let ts_day1 = 1_797_292_799_000;
    let first = write_text_history_clip(
        &folder,
        &config,
        content,
        &WriteClipOptions {
            created_at_ms: Some(ts_day1),
            sidecar: SidecarOption::Enabled(ClipOrigin {
                source_app: Some("com.apple.Terminal".to_owned()),
                source_app_name: None,
                device: Some("MacBook".to_owned()),
            }),
        },
    )
    .expect("write day1 clip");
    let ClipWriteOutcome::Written(first_written) = first else {
        panic!("expected Written");
    };
    let old_clip_abs = folder.root().join(&first_written.relative_path);
    let old_sidecar_abs = folder.root().join(
        first_written
            .sidecar_relative_path
            .as_deref()
            .expect("old sidecar"),
    );
    assert!(old_clip_abs.exists());
    assert!(old_sidecar_abs.exists());

    // Also drop a manual non-standard file with the exact same content; it must never be removed.
    let manual_abs = folder.history_dir().join("2026-12-14/manual_keep.txt");
    atomic_write(&manual_abs, content.as_bytes()).expect("write manual file");

    // Day 2: 2026-12-15T00:00:01.000Z
    let ts_day2 = 1_797_292_801_000;
    let second = write_text_history_clip(
        &folder,
        &config,
        content,
        &WriteClipOptions {
            created_at_ms: Some(ts_day2),
            sidecar: SidecarOption::Disabled,
        },
    )
    .expect("write day2 clip");
    let ClipWriteOutcome::Written(second_written) = second else {
        panic!("expected Written");
    };

    assert_eq!(
        second_written.replaced_paths,
        vec![first_written.relative_path]
    );
    assert!(folder.root().join(&second_written.relative_path).exists());
    assert!(!old_clip_abs.exists());
    assert!(!old_sidecar_abs.exists());
    assert!(manual_abs.exists());

    // Same-timestamp idempotent rewrite must not delete itself.
    let idempotent = write_text_history_clip(
        &folder,
        &config,
        content,
        &WriteClipOptions {
            created_at_ms: Some(ts_day2),
            sidecar: SidecarOption::Disabled,
        },
    )
    .expect("idempotent rewrite");
    let ClipWriteOutcome::Written(idempotent_written) = idempotent else {
        panic!("expected Written");
    };
    assert!(idempotent_written.replaced_paths.is_empty());
    assert!(folder
        .root()
        .join(&idempotent_written.relative_path)
        .exists());
}

#[test]
fn removes_empty_old_date_directory_after_cross_day_dedup() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let config = SyncConfig::default();

    let ts_day1 = 1_797_292_799_000; // 2026-12-14
    let ts_day2 = 1_797_292_801_000; // 2026-12-15

    write_text_history_clip(
        &folder,
        &config,
        "cross-day dedup",
        &WriteClipOptions {
            created_at_ms: Some(ts_day1),
            sidecar: SidecarOption::Disabled,
        },
    )
    .expect("write day 1");
    assert!(folder.history_dir().join("2026-12-14").is_dir());

    write_text_history_clip(
        &folder,
        &config,
        "cross-day dedup",
        &WriteClipOptions {
            created_at_ms: Some(ts_day2),
            sidecar: SidecarOption::Disabled,
        },
    )
    .expect("write day 2");
    assert!(!folder.history_dir().join("2026-12-14").exists());
    assert!(folder.history_dir().join("2026-12-15").is_dir());
}

#[test]
fn deduplicates_image_clips_across_pinned_and_history() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let config = SyncConfig::default();
    let png = sample_png_bytes(64, 64);

    let first = write_image_history_clip(
        &folder,
        &config,
        &png,
        &WriteClipOptions {
            created_at_ms: Some(1_797_292_799_000),
            sidecar: SidecarOption::Disabled,
        },
    )
    .expect("write first png");
    let ClipWriteOutcome::Written(first_written) = first else {
        panic!("expected Written");
    };

    let second = write_image_history_clip(
        &folder,
        &config,
        &png,
        &WriteClipOptions {
            created_at_ms: Some(1_797_292_801_000),
            sidecar: SidecarOption::Disabled,
        },
    )
    .expect("write duplicate png");
    let ClipWriteOutcome::Written(second_written) = second else {
        panic!("expected Written");
    };
    assert_eq!(
        second_written.replaced_paths,
        vec![first_written.relative_path]
    );
    assert!(folder.root().join(&second_written.relative_path).exists());

    // Standard pinned filename whose content was externally edited (stale hash8 in filename)
    // must still be detected by full-file BLAKE3 comparison.
    let stale_pinned_path = folder.pinned_dir().join("20261215T000000000Z_deadbeef.png");
    atomic_write(&stale_pinned_path, &png).expect("seed pinned png with stale hash8");
    let skipped = write_image_history_clip(
        &folder,
        &config,
        &png,
        &WriteClipOptions {
            created_at_ms: Some(1_797_292_802_000),
            sidecar: SidecarOption::Disabled,
        },
    )
    .expect("skip pinned png");
    assert!(matches!(
        skipped,
        ClipWriteOutcome::SkippedPinned {
            existing_relative_path,
            ..
        } if existing_relative_path == "pinned/20261215T000000000Z_deadbeef.png"
    ));
}

#[test]
fn same_path_rewrite_with_disabled_sidecar_removes_stale_sidecar() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let config = SyncConfig::default();
    let ts = 1_797_299_581_842;

    let first = write_text_history_clip(
        &folder,
        &config,
        "same-ms content",
        &WriteClipOptions {
            created_at_ms: Some(ts),
            sidecar: SidecarOption::Enabled(ClipOrigin {
                source_app: Some("com.apple.Terminal".to_owned()),
                source_app_name: None,
                device: None,
            }),
        },
    )
    .expect("write with sidecar");
    let ClipWriteOutcome::Written(first_written) = first else {
        panic!("expected Written");
    };
    let sidecar_abs = folder.root().join(
        first_written
            .sidecar_relative_path
            .as_deref()
            .expect("expected initial sidecar"),
    );
    assert!(sidecar_abs.exists());

    let second = write_text_history_clip(
        &folder,
        &config,
        "same-ms content",
        &WriteClipOptions {
            created_at_ms: Some(ts),
            sidecar: SidecarOption::Disabled,
        },
    )
    .expect("rewrite with disabled sidecar");
    let ClipWriteOutcome::Written(second_written) = second else {
        panic!("expected Written");
    };
    assert_eq!(second_written.sidecar_relative_path, None);
    assert!(!sidecar_abs.exists());
}

#[test]
fn whitespace_origin_does_not_create_sidecar_and_non_clip_extensions_stay_untouched() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let config = SyncConfig::default();

    let text = "keep backup files intact";
    let hash = blake3_hex(text.as_bytes());
    let non_clip_bak = folder
        .history_dir()
        .join(format!("2026-12-14/235959000_{}.bak", &hash[..8]));
    atomic_write(&non_clip_bak, text.as_bytes()).expect("write .bak file");

    let outcome = write_text_history_clip(
        &folder,
        &config,
        text,
        &WriteClipOptions {
            created_at_ms: Some(1_797_299_581_842),
            sidecar: SidecarOption::Enabled(ClipOrigin {
                source_app: Some("   ".to_owned()),
                source_app_name: Some(String::new()),
                device: None,
            }),
        },
    )
    .expect("write clip with blank origin");
    let ClipWriteOutcome::Written(written) = outcome else {
        panic!("expected Written");
    };
    assert_eq!(written.sidecar_relative_path, None);
    assert!(written.replaced_paths.is_empty());
    assert!(non_clip_bak.exists());

    assert!(matches!(
        history_relative_path(1_797_299_581_842, &hash, "../evil"),
        Err(FoldclipError::InvalidPath(_))
    ));
    assert!(matches!(
        history_relative_path(1_797_299_581_842, "short", "txt"),
        Err(FoldclipError::InvalidPath(_))
    ));
}

#[test]
fn pinned_relative_path_and_parse_roundtrip() {
    let ts = 1_797_299_581_842; // 2026-12-15T01:53:01.842Z
    let hash = blake3_hex(b"pinned roundtrip");
    let rel = pinned_relative_path(ts, &hash, "png").expect("build pinned path");
    assert_eq!(
        to_posix_path(&rel),
        format!("pinned/20261215T015301842Z_{}.png", &hash[..8])
    );

    let parsed = parse_pinned_relative_path(&rel).expect("parse pinned path");
    assert_eq!(parsed.created_at_ms, ts);
    assert_eq!(parsed.hash8, hash[..8]);
    assert_eq!(parsed.extension, "png");

    assert!(parse_pinned_relative_path(Path::new(
        "pinned/nested/20261215T015301842Z_a1b2c3d4.txt"
    ))
    .is_none());
    assert!(
        parse_pinned_relative_path(Path::new("history/20261215T015301842Z_a1b2c3d4.txt")).is_none()
    );
    assert!(matches!(
        pinned_relative_path(ts, &hash, "../bad"),
        Err(FoldclipError::InvalidPath(_))
    ));
}

#[test]
fn pin_and_unpin_standard_clip_with_sidecar_roundtrip_and_cleanup() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let config = SyncConfig::default();

    // 2026-12-15T01:53:01.842Z
    let ts = 1_797_299_581_842;
    let payload = "important command to pin";
    let outcome = write_text_history_clip(
        &folder,
        &config,
        payload,
        &WriteClipOptions {
            created_at_ms: Some(ts),
            sidecar: SidecarOption::Enabled(ClipOrigin {
                source_app: Some("com.apple.Terminal".to_owned()),
                source_app_name: Some("Terminal".to_owned()),
                device: Some("MacBook-Pro".to_owned()),
            }),
        },
    )
    .expect("write history clip");
    let ClipWriteOutcome::Written(written) = outcome else {
        panic!("expected Written");
    };

    let history_rel = Path::new(&written.relative_path);
    let history_sidecar_rel = written
        .sidecar_relative_path
        .as_deref()
        .expect("expected sidecar");

    let pinned = pin_clip(&folder, &config, history_rel).expect("pin clip");
    let expected_pinned_rel = format!(
        "pinned/20261215T015301842Z_{}.txt",
        &written.hash[..HASH_PREFIX_LEN]
    );
    let expected_pinned_sidecar = format!(
        "pinned/20261215T015301842Z_{}.meta.toml",
        &written.hash[..HASH_PREFIX_LEN]
    );

    assert_eq!(pinned.from_relative_path, written.relative_path);
    assert_eq!(pinned.to_relative_path, expected_pinned_rel);
    assert_eq!(
        pinned.from_sidecar_relative_path.as_deref(),
        Some(history_sidecar_rel)
    );
    assert_eq!(
        pinned.to_sidecar_relative_path.as_deref(),
        Some(expected_pinned_sidecar.as_str())
    );
    assert_eq!(pinned.zone, ClipZone::Pinned);
    assert_eq!(pinned.kind, ClipKind::Text);
    assert_eq!(pinned.hash, written.hash);
    assert_eq!(pinned.created_at_ms, ts);

    assert!(!folder.root().join(&written.relative_path).exists());
    assert!(!folder.root().join(history_sidecar_rel).exists());
    assert!(!folder.history_dir().join("2026-12-15").exists());
    assert_eq!(
        fs::read_to_string(folder.root().join(&pinned.to_relative_path)).expect("read pinned"),
        payload
    );
    let moved_meta =
        read_sidecar(&folder.root().join(&expected_pinned_sidecar)).expect("read pinned sidecar");
    assert_eq!(moved_meta.source_app.as_deref(), Some("com.apple.Terminal"));
    assert_eq!(moved_meta.device.as_deref(), Some("MacBook-Pro"));

    // Unpin back to history/YYYY-MM-DD/.
    let unpinned =
        unpin_clip(&folder, &config, Path::new(&pinned.to_relative_path)).expect("unpin clip");
    assert_eq!(unpinned.from_relative_path, expected_pinned_rel);
    assert_eq!(unpinned.to_relative_path, written.relative_path);
    assert_eq!(
        unpinned.from_sidecar_relative_path.as_deref(),
        Some(expected_pinned_sidecar.as_str())
    );
    assert_eq!(
        unpinned.to_sidecar_relative_path.as_deref(),
        Some(history_sidecar_rel)
    );
    assert_eq!(unpinned.zone, ClipZone::History);
    assert!(!folder.root().join(&expected_pinned_rel).exists());
    assert!(!folder.root().join(&expected_pinned_sidecar).exists());
    assert_eq!(
        fs::read_to_string(folder.root().join(&written.relative_path)).expect("read unpinned"),
        payload
    );
    assert!(folder.root().join(history_sidecar_rel).exists());
}

#[test]
fn pin_image_without_sidecar_keeps_non_empty_date_dir_and_unpins_across_utc_day() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let config = SyncConfig::default();

    let png = sample_png_bytes(320, 240);
    // 2026-12-14T23:59:59.500Z
    let ts = 1_797_292_799_500;
    let first = write_image_history_clip(
        &folder,
        &config,
        &png,
        &WriteClipOptions {
            created_at_ms: Some(ts),
            sidecar: SidecarOption::Disabled,
        },
    )
    .expect("write png");
    let ClipWriteOutcome::Written(img_written) = first else {
        panic!("expected Written");
    };

    // Sibling clip in the same UTC date directory must prevent removing 2026-12-14/.
    let sibling = write_text_history_clip(
        &folder,
        &config,
        "sibling stays in date dir",
        &WriteClipOptions {
            created_at_ms: Some(ts - 10_000),
            sidecar: SidecarOption::Disabled,
        },
    )
    .expect("write sibling");
    let ClipWriteOutcome::Written(sibling_written) = sibling else {
        panic!("expected Written");
    };

    let pinned =
        pin_clip(&folder, &config, Path::new(&img_written.relative_path)).expect("pin png");
    assert_eq!(pinned.from_sidecar_relative_path, None);
    assert_eq!(pinned.to_sidecar_relative_path, None);
    assert_eq!(
        pinned.to_relative_path,
        format!("pinned/20261214T235959500Z_{}.png", &img_written.hash[..8])
    );
    assert!(folder.history_dir().join("2026-12-14").is_dir());
    assert!(folder.root().join(&sibling_written.relative_path).exists());

    let unpinned =
        unpin_clip(&folder, &config, Path::new(&pinned.to_relative_path)).expect("unpin png");
    assert_eq!(unpinned.to_relative_path, img_written.relative_path);
    assert_eq!(
        fs::read(folder.root().join(&unpinned.to_relative_path)).expect("read unpinned png"),
        png
    );
}

#[test]
fn pin_and_unpin_manual_files_and_reject_conflicts_or_invalid_paths() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let config = SyncConfig::default();

    // Manual markdown file in history/ with paired sidecar timestamp.
    let manual_hist = folder.history_dir().join("notes/todo.MD");
    let manual_body = b"- [x] verify manual pin";
    atomic_write(&manual_hist, manual_body).expect("write manual md");
    let manual_ts = 1_797_299_581_842; // 2026-12-15T01:53:01.842Z
    write_sidecar(
        &manual_hist,
        &SidecarMetadata {
            schema: SidecarMetadata::CURRENT_SCHEMA,
            created_at_ms: manual_ts,
            source_app: None,
            source_app_name: Some("Finder".to_owned()),
            device: None,
        },
    )
    .expect("write manual sidecar");

    let hash = blake3_hex(manual_body);
    let pinned =
        pin_clip(&folder, &config, Path::new("history/notes/todo.MD")).expect("pin manual md");
    assert_eq!(
        pinned.to_relative_path,
        format!("pinned/20261215T015301842Z_{}.md", &hash[..8])
    );
    assert!(!folder.history_dir().join("notes").exists());

    // Attempting to unpin when target in history/ already exists returns AlreadyExists and keeps pinned file.
    let conflict_target = folder
        .root()
        .join(format!("history/2026-12-15/015301842_{}.md", &hash[..8]));
    atomic_write(&conflict_target, manual_body).expect("write conflicting target");
    let err = unpin_clip(&folder, &config, Path::new(&pinned.to_relative_path))
        .expect_err("expected AlreadyExists");
    assert!(matches!(err, FoldclipError::AlreadyExists(_)));
    assert!(folder.root().join(&pinned.to_relative_path).exists());

    // Manual file dropped directly in pinned/ can be unpinned cleanly.
    let manual_pinned = folder.pinned_dir().join("readme.txt");
    atomic_write(&manual_pinned, b"manual pinned body").expect("write manual pinned");
    let unpinned_manual =
        unpin_clip(&folder, &config, Path::new("pinned/readme.txt")).expect("unpin manual");
    assert_eq!(unpinned_manual.zone, ClipZone::History);
    assert!(!manual_pinned.exists());
    assert!(folder
        .root()
        .join(&unpinned_manual.to_relative_path)
        .exists());

    // Invalid path / wrong zone / sidecar / missing file rejections.
    assert!(matches!(
        pin_clip(&folder, &config, Path::new("pinned/anything.txt")),
        Err(FoldclipError::InvalidPath(_))
    ));
    assert!(matches!(
        unpin_clip(
            &folder,
            &config,
            Path::new("history/2026-12-15/anything.txt")
        ),
        Err(FoldclipError::InvalidPath(_))
    ));
    assert!(matches!(
        pin_clip(&folder, &config, Path::new("history/../pinned/secret.txt")),
        Err(FoldclipError::InvalidPath(_))
    ));
    assert!(matches!(
        pin_clip(
            &folder,
            &config,
            Path::new("history/2026-12-15/missing.txt")
        ),
        Err(FoldclipError::NotFound(_))
    ));
    assert!(matches!(
        pin_clip(
            &folder,
            &config,
            Path::new("history/2026-12-15/015301842_a1b2c3d4.meta.toml")
        ),
        Err(FoldclipError::InvalidPath(_))
    ));
}

#[test]
fn delete_clip_removes_payload_sidecar_and_empty_dirs() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let config = SyncConfig::default();

    let sidecar_option = || {
        SidecarOption::Enabled(ClipOrigin {
            source_app: Some("com.example.app".to_owned()),
            source_app_name: Some("Example".to_owned()),
            device: None,
        })
    };
    let first = write_text_history_clip(
        &folder,
        &config,
        "first clip to delete",
        &WriteClipOptions {
            created_at_ms: Some(1_797_299_581_842),
            sidecar: sidecar_option(),
        },
    )
    .expect("write first clip");
    let ClipWriteOutcome::Written(first) = first else {
        panic!("expected Written first clip");
    };
    let second = write_text_history_clip(
        &folder,
        &config,
        "second clip to pin and delete",
        &WriteClipOptions {
            created_at_ms: Some(1_797_299_582_842),
            sidecar: sidecar_option(),
        },
    )
    .expect("write second clip");
    let ClipWriteOutcome::Written(second) = second else {
        panic!("expected Written second clip");
    };
    let first_sidecar = first.sidecar_relative_path.clone().expect("first sidecar");
    let pinned = pin_clip(&folder, &config, Path::new(&second.relative_path)).expect("pin second");
    let pinned_sidecar = pinned
        .to_sidecar_relative_path
        .clone()
        .expect("pinned sidecar");

    delete_clip(&folder, Path::new(&first.relative_path)).expect("delete first clip");
    assert!(!folder.root().join(&first.relative_path).exists());
    assert!(!folder.root().join(&first_sidecar).exists());
    assert!(!folder.history_dir().join("2026-12-15").exists());
    assert!(folder.history_dir().is_dir());
    assert!(folder.root().join(&pinned.to_relative_path).is_file());

    delete_clip(&folder, Path::new(&pinned.to_relative_path)).expect("delete pinned clip");
    assert!(!folder.root().join(&pinned.to_relative_path).exists());
    assert!(!folder.root().join(&pinned_sidecar).exists());
    assert!(folder.pinned_dir().is_dir());

    assert!(matches!(
        delete_clip(&folder, Path::new("history/2026-12-15/missing.txt")),
        Err(FoldclipError::NotFound(_))
    ));
    assert!(matches!(
        delete_clip(&folder, Path::new("history/../pinned/secret.txt")),
        Err(FoldclipError::InvalidPath(_))
    ));
    assert!(matches!(
        delete_clip(
            &folder,
            Path::new("history/2026-12-15/015301842_a1b2c3d4.meta.toml")
        ),
        Err(FoldclipError::InvalidPath(_))
    ));
    assert!(matches!(
        delete_clip(&folder, Path::new("history/notes/todo.exe")),
        Err(FoldclipError::InvalidPath(_))
    ));
    let dir_clip = folder.history_dir().join("folder.txt");
    fs::create_dir_all(&dir_clip).expect("create directory named like a clip");
    assert!(matches!(
        delete_clip(&folder, Path::new("history/folder.txt")),
        Err(FoldclipError::InvalidPath(_))
    ));
}

#[test]
fn promote_history_clip_moves_across_dates_updates_sidecar_and_cleans_empty_dir() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let config = SyncConfig::default();

    let old_ts = 1_797_213_181_842; // 2026-12-14T01:53:01.842Z
    let new_ts = 1_797_299_581_842; // 2026-12-15T01:53:01.842Z
    let outcome = write_text_history_clip(
        &folder,
        &config,
        "promote me",
        &WriteClipOptions {
            created_at_ms: Some(old_ts),
            sidecar: SidecarOption::Enabled(ClipOrigin {
                source_app: Some("com.apple.Terminal".to_owned()),
                source_app_name: Some("Terminal".to_owned()),
                device: Some("MacBook-Pro".to_owned()),
            }),
        },
    )
    .expect("write old text clip");
    let ClipWriteOutcome::Written(written) = outcome else {
        panic!("expected Written");
    };
    let old_sidecar = written.sidecar_relative_path.clone().expect("old sidecar");

    let promoted =
        promote_history_clip_at(&folder, &config, Path::new(&written.relative_path), new_ts)
            .expect("promote clip");
    let PromoteClipOutcome::Promoted(moved) = promoted else {
        panic!("expected Promoted, got {promoted:?}");
    };

    assert_eq!(moved.zone, ClipZone::History);
    assert_eq!(moved.kind, ClipKind::Text);
    assert_eq!(moved.created_at_ms, new_ts);
    assert_eq!(moved.from_relative_path, written.relative_path);
    assert!(moved.to_relative_path.starts_with("history/2026-12-15/"));
    let new_sidecar = moved
        .to_sidecar_relative_path
        .clone()
        .expect("new sidecar path");

    assert!(!folder.root().join(&written.relative_path).exists());
    assert!(!folder.root().join(&old_sidecar).exists());
    assert!(!folder.history_dir().join("2026-12-14").exists());
    assert_eq!(
        fs::read_to_string(folder.root().join(&moved.to_relative_path)).expect("read promoted"),
        "promote me"
    );

    let sidecar = read_sidecar(&folder.root().join(&new_sidecar)).expect("read updated sidecar");
    assert_eq!(sidecar.created_at_ms, new_ts);
    assert_eq!(sidecar.source_app.as_deref(), Some("com.apple.Terminal"));
    assert_eq!(sidecar.source_app_name.as_deref(), Some("Terminal"));
    assert_eq!(sidecar.device.as_deref(), Some("MacBook-Pro"));

    // Promoting again to the same timestamp is a no-op skip.
    let same_ts =
        promote_history_clip_at(&folder, &config, Path::new(&moved.to_relative_path), new_ts)
            .expect("same ts promote");
    assert_eq!(
        same_ts,
        PromoteClipOutcome::Skipped {
            relative_path: moved.to_relative_path.clone(),
            reason: PromoteSkipReason::AlreadyCurrent,
        }
    );

    // Same-date promotion preserves the directory when another clip remains.
    let sibling = write_text_history_clip(
        &folder,
        &config,
        "sibling clip",
        &WriteClipOptions {
            created_at_ms: Some(new_ts + 1_000),
            sidecar: SidecarOption::Disabled,
        },
    )
    .expect("write sibling");
    let ClipWriteOutcome::Written(sibling) = sibling else {
        panic!("expected Written sibling");
    };
    let promoted_no_sidecar = promote_history_clip_at(
        &folder,
        &config,
        Path::new(&sibling.relative_path),
        new_ts + 5_000,
    )
    .expect("promote without sidecar");
    let PromoteClipOutcome::Promoted(moved_sibling) = promoted_no_sidecar else {
        panic!("expected Promoted sibling");
    };
    assert_eq!(moved_sibling.from_sidecar_relative_path, None);
    assert_eq!(moved_sibling.to_sidecar_relative_path, None);
    assert!(folder.history_dir().join("2026-12-15").is_dir());
    assert!(folder.root().join(&moved.to_relative_path).is_file());
    assert!(folder
        .root()
        .join(&moved_sibling.to_relative_path)
        .is_file());
}

#[test]
fn promote_history_clip_handles_images_skips_pinned_and_manual_and_validates_errors() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let config = SyncConfig::default();

    // Image history clip promoted to current UTC time.
    let png = sample_png_bytes(32, 32);
    let image_outcome = write_image_history_clip(
        &folder,
        &config,
        &png,
        &WriteClipOptions {
            created_at_ms: Some(1_700_000_000_000),
            sidecar: SidecarOption::Disabled,
        },
    )
    .expect("write image clip");
    let ClipWriteOutcome::Written(image_written) = image_outcome else {
        panic!("expected Written image");
    };
    let promoted_image =
        promote_history_clip(&folder, &config, Path::new(&image_written.relative_path))
            .expect("promote image");
    let PromoteClipOutcome::Promoted(moved_image) = promoted_image else {
        panic!("expected Promoted image");
    };
    assert_eq!(moved_image.kind, ClipKind::Image);
    assert!(moved_image.created_at_ms > 1_700_000_000_000);
    assert!(!folder.root().join(&image_written.relative_path).exists());
    assert!(folder.root().join(&moved_image.to_relative_path).is_file());

    // Pinned clip is skipped untouched.
    let pinned = pin_clip(&folder, &config, Path::new(&moved_image.to_relative_path))
        .expect("pin image clip");
    let skipped_pinned =
        promote_history_clip(&folder, &config, Path::new(&pinned.to_relative_path))
            .expect("promote pinned clip should skip");
    assert_eq!(
        skipped_pinned,
        PromoteClipOutcome::Skipped {
            relative_path: pinned.to_relative_path.clone(),
            reason: PromoteSkipReason::Pinned,
        }
    );
    assert!(folder.root().join(&pinned.to_relative_path).is_file());

    // Manually placed non-standard history file is skipped untouched.
    let manual_rel = "history/2026-12-15/my_manual_note.md";
    atomic_write(&folder.root().join(manual_rel), b"# manual note").expect("write manual file");
    let skipped_manual =
        promote_history_clip(&folder, &config, Path::new(manual_rel)).expect("skip manual file");
    assert_eq!(
        skipped_manual,
        PromoteClipOutcome::Skipped {
            relative_path: manual_rel.to_owned(),
            reason: PromoteSkipReason::NonStandardFilename,
        }
    );
    assert!(folder.root().join(manual_rel).is_file());

    // Missing and invalid paths return explicit errors.
    assert!(matches!(
        promote_history_clip(
            &folder,
            &config,
            Path::new("history/2026-12-15/015301842_a1b2c3d4.txt")
        ),
        Err(FoldclipError::NotFound(_))
    ));
    assert!(matches!(
        promote_history_clip(&folder, &config, Path::new("history/../pinned/secret.txt")),
        Err(FoldclipError::InvalidPath(_))
    ));
    assert!(matches!(
        promote_history_clip(&folder, &config, Path::new("snippets/group/note.md")),
        Err(FoldclipError::InvalidPath(_))
    ));
    assert!(matches!(
        promote_history_clip(
            &folder,
            &config,
            Path::new("history/2026-12-15/015301842_a1b2c3d4.meta.toml")
        ),
        Err(FoldclipError::InvalidPath(_))
    ));
}

#[test]
fn write_text_history_clip_same_ms_uppercase_ext_does_not_self_delete() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let config = SyncConfig::default();

    let ts = 1_797_299_581_842;
    let payload = "same millisecond uppercase ext dedup";
    let hash = blake3_hex(payload.as_bytes());
    let upper_rel = format!("history/2026-12-15/015301842_{}.TXT", &hash[..8]);
    let upper_abs = folder.root().join(&upper_rel);
    atomic_write(&upper_abs, payload.as_bytes()).expect("write uppercase .TXT clip");

    let outcome = write_text_history_clip(
        &folder,
        &config,
        payload,
        &WriteClipOptions {
            created_at_ms: Some(ts),
            sidecar: SidecarOption::Disabled,
        },
    )
    .expect("rewrite clip at same millisecond");
    let ClipWriteOutcome::Written(written) = outcome else {
        panic!("expected Written outcome");
    };

    let expected_lower_rel = format!("history/2026-12-15/015301842_{}.txt", &hash[..8]);
    assert_eq!(written.relative_path, expected_lower_rel);
    assert!(
        written.replaced_paths.is_empty(),
        "case-only extension rewrite at the same millisecond must not mark itself as replaced"
    );
    let new_abs = folder.root().join(&written.relative_path);
    assert!(
        new_abs.is_file(),
        "newly written lowercase .txt clip must remain on disk"
    );
    assert_eq!(
        fs::read_to_string(&new_abs).expect("read surviving clip"),
        payload
    );
}
