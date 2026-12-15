//! Integration tests for `foldclip_core::clip_scan` compatibility parsing and zone scanning.

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path};

use common::sample_png_bytes;
use foldclip_core::sidecar::write_sidecar;
use foldclip_core::{
    atomic_write, blake3_hex, inspect_clip_file, scan_clips, scan_zone_clips,
    write_text_history_clip, ClipKind, ClipWarningKind, ClipWriteOutcome, ClipZone,
    SidecarMetadata, SidecarOption, SyncConfig, SyncFolder, TimestampSource, WriteClipOptions,
};
use tempfile::TempDir;

const EXPECTED_HASH_READ_BUFFER_SIZE: usize = 64 * 1024;
const EXPECTED_MAX_PREVIEW_BYTES: usize = 512;

fn sample_jpeg_bytes(width: u16, height: u16) -> Vec<u8> {
    let mut out = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x06, b'J', b'F', b'I', b'F'];
    out.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x0B, 0x08]);
    out.extend_from_slice(&height.to_be_bytes());
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(&[0x03, 0x01, 0x11, 0x00, 0xFF, 0xD9]);
    out
}

fn sample_webp_bytes(width: u16, height: u16) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&22u32.to_le_bytes());
    out.extend_from_slice(b"WEBP");
    out.extend_from_slice(b"VP8 ");
    out.extend_from_slice(&10u32.to_le_bytes());
    out.extend_from_slice(&[0x10, 0x00, 0x00, 0x9d, 0x01, 0x2a]);
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out
}

fn sample_gif_bytes(width: u16, height: u16) -> Vec<u8> {
    let mut out = Vec::from(b"GIF89a".as_slice());
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(&[0, 0, 0]);
    out
}

fn to_posix_path(rel_path: &Path) -> String {
    let mut segments = Vec::new();
    for component in rel_path.components() {
        if let Component::Normal(segment) = component {
            segments.push(segment.to_string_lossy().into_owned());
        }
    }
    segments.join("/")
}

fn snapshot_tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        let mut entries: Vec<_> = fs::read_dir(dir)
            .expect("read dir")
            .collect::<Result<Vec<_>, _>>()
            .expect("dir entries");
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            let rel = path.strip_prefix(base).expect("strip prefix");
            if entry.file_type().expect("file type").is_dir() {
                walk(base, &path, out);
            } else {
                out.insert(
                    to_posix_path(rel),
                    fs::read(&path).expect("read snapshot bytes"),
                );
            }
        }
    }

    let mut map = BTreeMap::new();
    walk(root, root, &mut map);
    map
}

#[test]
fn recognizes_all_whitelisted_text_and_image_formats_without_modifying_manual_files() {
    let temp = TempDir::new().expect("create temp dir");
    // Verify dot-prefixed ancestor directories (e.g. ~/.config/foldclip) never break scanning.
    let folder = SyncFolder::init(temp.path().join(".config/foldclip")).expect("init sync folder");
    let config = SyncConfig::default();

    let text_cases = [
        ("history/note.txt", "plain text"),
        ("history/2026-12-15/readme.MD", "# Markdown Title\nBody"),
        ("history/config.json", "{\"ok\":true}"),
        ("history/ci.yaml", "name: ci\n"),
        ("history/compose.yml", "services: {}\n"),
        ("history/cargo.toml", "[package]\nname = \"demo\"\n"),
        ("history/table.csv", "a,b\n1,2\n"),
        ("pinned/build.log", "INFO started\n"),
    ];
    for (rel, body) in text_cases {
        atomic_write(&folder.root().join(rel), body.as_bytes()).expect("write manual text");
    }

    let image_cases: [(&str, Vec<u8>, u32, u32); 5] = [
        ("history/shot.png", sample_png_bytes(100, 50), 100, 50),
        ("history/photo.jpg", sample_jpeg_bytes(640, 480), 640, 480),
        ("history/pic.JPEG", sample_jpeg_bytes(800, 600), 800, 600),
        ("pinned/sticker.webp", sample_webp_bytes(320, 240), 320, 240),
        ("pinned/anim.gif", sample_gif_bytes(64, 32), 64, 32),
    ];
    for (rel, bytes, _, _) in &image_cases {
        atomic_write(&folder.root().join(rel), bytes).expect("write manual image");
    }

    // Ignored / unsupported entries must stay untouched and emit no warnings.
    atomic_write(&folder.history_dir().join(".DS_Store"), b"junk").expect("write .DS_Store");
    atomic_write(&folder.history_dir().join("Thumbs.db"), b"junk").expect("write Thumbs.db");
    atomic_write(&folder.pinned_dir().join("desktop.ini"), b"junk").expect("write desktop.ini");
    atomic_write(&folder.history_dir().join("archive.zip"), b"PK\x03\x04").expect("write zip");
    atomic_write(
        &folder
            .pinned_dir()
            .join("note.sync-conflict-20261215-010203-ABC.txt"),
        b"conflict",
    )
    .expect("write syncthing conflict");

    let before = snapshot_tree(folder.root());

    let result = scan_clips(&folder, &config).expect("scan clips");
    assert!(
        result.warnings.is_empty(),
        "unexpected warnings: {:?}",
        result.warnings
    );
    assert_eq!(result.clips.len(), text_cases.len() + image_cases.len());

    // Pinned items appear before history items.
    let first_history_idx = result
        .clips
        .iter()
        .position(|clip| clip.zone == ClipZone::History)
        .expect("expected history clips");
    assert!(result.clips[..first_history_idx]
        .iter()
        .all(|clip| clip.zone == ClipZone::Pinned));
    assert!(result.clips[first_history_idx..]
        .iter()
        .all(|clip| clip.zone == ClipZone::History));

    for (rel, body) in text_cases {
        let clip = result
            .clips
            .iter()
            .find(|clip| clip.relative_path == rel)
            .unwrap_or_else(|| panic!("missing scanned text clip {rel}"));
        assert_eq!(clip.kind, ClipKind::Text);
        assert!(!clip.is_standard_filename);
        assert_eq!(clip.hash, blake3_hex(body.as_bytes()));
        assert_eq!(clip.preview_text, body);
        assert_eq!(clip.timestamp_source, TimestampSource::ModifiedTime);
    }

    for (rel, bytes, width, height) in &image_cases {
        let clip = result
            .clips
            .iter()
            .find(|clip| clip.relative_path == *rel)
            .unwrap_or_else(|| panic!("missing scanned image clip {rel}"));
        assert_eq!(clip.kind, ClipKind::Image);
        assert!(!clip.is_standard_filename);
        assert_eq!(clip.hash, blake3_hex(bytes));
        assert_eq!(clip.image_width, Some(*width));
        assert_eq!(clip.image_height, Some(*height));
        assert!(clip.preview_text.is_empty());
    }

    let after = snapshot_tree(folder.root());
    assert_eq!(
        before, after,
        "manual files must never be modified or renamed"
    );
}

#[test]
fn streams_utf8_across_64kib_boundary_and_bounds_preview_text() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let config = SyncConfig::default();

    // Place a 4-byte UTF-8 emoji ('🚀') straddling the 64 KiB read buffer boundary.
    let mut payload = vec![b'a'; EXPECTED_HASH_READ_BUFFER_SIZE - 2];
    payload.extend_from_slice("🚀".as_bytes());
    payload.extend_from_slice(b"tail");
    let manual_path = folder.history_dir().join("large_utf8.txt");
    atomic_write(&manual_path, &payload).expect("write cross-boundary utf8");

    let parsed = inspect_clip_file(&folder, &config, Path::new("history/large_utf8.txt"))
        .expect("inspect cross-boundary utf8");
    assert_eq!(parsed.hash, blake3_hex(&payload));
    assert_eq!(parsed.byte_size, u64::try_from(payload.len()).expect("len"));
    assert!(parsed.preview_text.len() <= EXPECTED_MAX_PREVIEW_BYTES);
    assert_eq!(parsed.preview_text, "a".repeat(EXPECTED_MAX_PREVIEW_BYTES));

    // Verify preview truncation respects UTF-8 character boundaries when an emoji crosses EXPECTED_MAX_PREVIEW_BYTES.
    let mut boundary_preview_payload = "a".repeat(EXPECTED_MAX_PREVIEW_BYTES - 2);
    boundary_preview_payload.push_str("🚀tail");
    atomic_write(
        &folder.history_dir().join("preview_boundary.txt"),
        boundary_preview_payload.as_bytes(),
    )
    .expect("write preview boundary");
    let preview_parsed =
        inspect_clip_file(&folder, &config, Path::new("history/preview_boundary.txt"))
            .expect("inspect preview boundary");
    assert_eq!(
        preview_parsed.preview_text,
        "a".repeat(EXPECTED_MAX_PREVIEW_BYTES - 2)
    );
}

#[test]
fn enforces_three_tier_timestamp_fallback_and_handles_corrupt_sidecar() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let config = SyncConfig::default();

    // Tier 1: standard path timestamp wins over sidecar timestamp.
    let path_ts = 1_797_299_581_842; // 2026-12-15T01:53:01.842Z
    let outcome = write_text_history_clip(
        &folder,
        &config,
        "standard clip",
        &WriteClipOptions {
            created_at_ms: Some(path_ts),
            sidecar: SidecarOption::Disabled,
        },
    )
    .expect("write standard clip");
    let ClipWriteOutcome::Written(std_written) = outcome else {
        panic!("expected Written");
    };
    let std_abs = folder.root().join(&std_written.relative_path);
    write_sidecar(
        &std_abs,
        &SidecarMetadata {
            schema: SidecarMetadata::CURRENT_SCHEMA,
            created_at_ms: 1_700_000_000_000,
            source_app: Some("com.apple.Safari".to_owned()),
            source_app_name: Some("Safari".to_owned()),
            device: Some("Mac".to_owned()),
        },
    )
    .expect("write sidecar with different ts");

    let tier1 = inspect_clip_file(&folder, &config, Path::new(&std_written.relative_path))
        .expect("inspect tier 1");
    assert!(tier1.is_standard_filename);
    assert_eq!(tier1.timestamp_source, TimestampSource::Filename);
    assert_eq!(tier1.created_at_ms, path_ts);
    assert_eq!(tier1.source_app.as_deref(), Some("com.apple.Safari"));

    // Tier 2: manual file with valid sidecar uses sidecar created_at_ms.
    let manual_sidecar_ts = 1_750_000_000_123;
    let manual_with_sidecar = folder.pinned_dir().join("snippet_like.md");
    atomic_write(&manual_with_sidecar, b"manual with sidecar").expect("write manual");
    write_sidecar(
        &manual_with_sidecar,
        &SidecarMetadata {
            schema: SidecarMetadata::CURRENT_SCHEMA,
            created_at_ms: manual_sidecar_ts,
            source_app: None,
            source_app_name: Some("Finder".to_owned()),
            device: Some("Studio".to_owned()),
        },
    )
    .expect("write manual sidecar");

    let tier2 = inspect_clip_file(&folder, &config, Path::new("pinned/snippet_like.md"))
        .expect("inspect tier 2");
    assert!(!tier2.is_standard_filename);
    assert_eq!(tier2.timestamp_source, TimestampSource::Sidecar);
    assert_eq!(tier2.created_at_ms, manual_sidecar_ts);
    assert_eq!(tier2.source_app_name.as_deref(), Some("Finder"));

    // Tier 3: manual file with malformed sidecar falls back to mtime and emits InvalidSidecar warning.
    let manual_bad_sidecar = folder.history_dir().join("bad_meta.txt");
    atomic_write(&manual_bad_sidecar, b"content survives broken sidecar")
        .expect("write manual bad sidecar clip");
    atomic_write(
        &folder.history_dir().join("bad_meta.meta.toml"),
        b"schema = \"bad\"",
    )
    .expect("write corrupt sidecar");

    // Tier 3b: manual file with out-of-range sidecar created_at_ms also falls back to mtime and warns.
    let manual_bad_ts = folder.history_dir().join("bad_ts.txt");
    atomic_write(&manual_bad_ts, b"content survives negative sidecar ts")
        .expect("write manual bad ts clip");
    write_sidecar(
        &manual_bad_ts,
        &SidecarMetadata {
            schema: SidecarMetadata::CURRENT_SCHEMA,
            created_at_ms: -42,
            source_app: None,
            source_app_name: None,
            device: None,
        },
    )
    .expect("write negative ts sidecar");

    let scanned = scan_zone_clips(&folder, &config, ClipZone::History).expect("scan history");
    let tier3 = scanned
        .clips
        .iter()
        .find(|clip| clip.relative_path == "history/bad_meta.txt")
        .expect("manual clip with corrupt sidecar still included");
    assert_eq!(tier3.timestamp_source, TimestampSource::ModifiedTime);
    assert!(scanned.warnings.iter().any(|warning| {
        warning.kind == ClipWarningKind::InvalidSidecar
            && warning.relative_path == "history/bad_meta.meta.toml"
    }));

    let tier3b = scanned
        .clips
        .iter()
        .find(|clip| clip.relative_path == "history/bad_ts.txt")
        .expect("manual clip with negative sidecar ts still included");
    assert_eq!(tier3b.timestamp_source, TimestampSource::ModifiedTime);
    assert!(scanned.warnings.iter().any(|warning| {
        warning.kind == ClipWarningKind::InvalidSidecar
            && warning.relative_path == "history/bad_ts.meta.toml"
    }));
}

#[test]
fn rejects_invalid_utf8_forged_images_and_oversized_manual_files_with_warnings() {
    let temp = TempDir::new().expect("create temp dir");
    let folder = SyncFolder::init(temp.path()).expect("init sync folder");
    let mut config = SyncConfig::default();
    config.history.max_text_size_mb = 1;
    config.history.max_image_size_mb = 1;

    atomic_write(
        &folder.history_dir().join("bad_utf8.txt"),
        &[0xFF, 0xFE, 0x00],
    )
    .expect("write invalid utf8");
    atomic_write(
        &folder.history_dir().join("forged.png"),
        b"not actually png",
    )
    .expect("write forged png");
    atomic_write(
        &folder.history_dir().join("mismatched.jpg"),
        &sample_png_bytes(32, 32),
    )
    .expect("write png bytes with .jpg extension");
    atomic_write(
        &folder.pinned_dir().join("too_big.log"),
        &vec![b'x'; (1024 * 1024) + 1],
    )
    .expect("write oversized text");
    let mut oversized_png = sample_png_bytes(16, 16);
    oversized_png.resize((1024 * 1024) + 1, 0);
    atomic_write(&folder.pinned_dir().join("too_big.png"), &oversized_png)
        .expect("write oversized png");

    let before = snapshot_tree(folder.root());
    let scanned = scan_clips(&folder, &config).expect("scan with invalid files");
    assert!(scanned.clips.is_empty());

    let warning_kinds: Vec<(&str, ClipWarningKind)> = scanned
        .warnings
        .iter()
        .map(|warning| (warning.relative_path.as_str(), warning.kind))
        .collect();
    assert!(warning_kinds.contains(&("history/bad_utf8.txt", ClipWarningKind::InvalidUtf8)));
    assert!(warning_kinds.contains(&("history/forged.png", ClipWarningKind::InvalidImage)));
    assert!(warning_kinds.contains(&("history/mismatched.jpg", ClipWarningKind::InvalidImage)));
    assert!(warning_kinds.contains(&("pinned/too_big.log", ClipWarningKind::PayloadTooLarge)));
    assert!(warning_kinds.contains(&("pinned/too_big.png", ClipWarningKind::PayloadTooLarge)));

    let after = snapshot_tree(folder.root());
    assert_eq!(before, after, "rejected manual files must remain untouched");
}
