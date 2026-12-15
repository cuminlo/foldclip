//! Integration tests for background WebP thumbnail generation, cache cleanup, and memory
//! trimming.

use std::fs;
use std::io::Cursor;

use foldclip_core::{
    write_image_history_clip, write_text_history_clip, ClipWriteOutcome, DisplayConfig,
    FoldclipError, LocalCache, SyncConfig, SyncFolder, WriteClipOptions, THUMBNAILS_DIR_NAME,
    THUMBNAIL_MAX_DIMENSION,
};
use image::codecs::gif::GifEncoder;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::codecs::webp::WebPEncoder;
use image::{ExtendedColorType, ImageEncoder, ImageReader};
use tempfile::TempDir;

const BASE_TS_MS: i64 = 1_797_299_580_000;

fn setup_env() -> (TempDir, SyncFolder, TempDir, LocalCache, SyncConfig) {
    let sync_temp = TempDir::new().expect("create sync temp dir");
    let cache_temp = TempDir::new().expect("create cache temp dir");
    let folder = SyncFolder::init(sync_temp.path()).expect("init sync folder");
    let cache = LocalCache::open(&folder, cache_temp.path()).expect("open local cache");
    (sync_temp, folder, cache_temp, cache, SyncConfig::default())
}

fn sample_rgb(width: u32, height: u32) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((width * height * 3) as usize);
    for y in 0..height {
        for x in 0..width {
            pixels.extend_from_slice(&[
                ((x * 255) / width.max(1)) as u8,
                ((y * 255) / height.max(1)) as u8,
                (((x + y) * 127) / (width + height).max(1)) as u8,
            ]);
        }
    }
    pixels
}

enum TestFormat {
    Png,
    Jpeg,
    WebP,
    Gif,
}

fn encode_format(format: &TestFormat, width: u32, height: u32) -> Vec<u8> {
    let pixels = sample_rgb(width, height);
    let mut bytes = Vec::new();
    match format {
        TestFormat::Png => {
            PngEncoder::new(&mut bytes)
                .write_image(&pixels, width, height, ExtendedColorType::Rgb8)
                .expect("encode png");
        }
        TestFormat::Jpeg => {
            JpegEncoder::new_with_quality(&mut bytes, 90)
                .write_image(&pixels, width, height, ExtendedColorType::Rgb8)
                .expect("encode jpeg");
        }
        TestFormat::WebP => {
            WebPEncoder::new_lossless(&mut bytes)
                .write_image(&pixels, width, height, ExtendedColorType::Rgb8)
                .expect("encode webp");
        }
        TestFormat::Gif => {
            GifEncoder::new(&mut bytes)
                .write_image(&pixels, width, height, ExtendedColorType::Rgb8)
                .expect("encode gif");
        }
    }
    bytes
}

fn write_image(folder: &SyncFolder, config: &SyncConfig, bytes: &[u8], ts: i64) -> String {
    let options = WriteClipOptions {
        created_at_ms: Some(ts),
        ..WriteClipOptions::default()
    };
    match write_image_history_clip(folder, config, bytes, &options).expect("write image clip") {
        ClipWriteOutcome::Written(written) => written.relative_path,
        ClipWriteOutcome::SkippedPinned { .. } => panic!("unexpected pinned dedup hit"),
    }
}

fn thumbnail_dimensions(bytes: &[u8]) -> (u32, u32) {
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .expect("guess thumbnail format");
    let decoded = reader.decode().expect("decode thumbnail");
    (decoded.width(), decoded.height())
}

#[test]
fn generates_bounded_webp_thumbnails_for_png_jpeg_webp_and_gif_clips() {
    let (_sync_temp, folder, _cache_temp, mut cache, config) = setup_env();
    let formats = [
        TestFormat::Png,
        TestFormat::Jpeg,
        TestFormat::WebP,
        TestFormat::Gif,
    ];
    let mut relative_paths = Vec::new();
    for (index, format) in formats.iter().enumerate() {
        let bytes = encode_format(format, 800, 400);
        relative_paths.push(write_image(
            &folder,
            &config,
            &bytes,
            BASE_TS_MS + i64::try_from(index).expect("index fits"),
        ));
    }

    let report = cache
        .reconcile(&folder, &config)
        .expect("reconcile image clips");
    assert_eq!(report.clips_added, formats.len());
    cache.flush_thumbnails().expect("flush thumbnails");

    let overview = cache
        .query_history_overview(&DisplayConfig::default())
        .expect("query overview");
    assert_eq!(overview.visible_history.len(), formats.len());
    assert!(!folder.root().join(THUMBNAILS_DIR_NAME).exists());

    for rel in &relative_paths {
        let summary = overview
            .visible_history
            .iter()
            .find(|clip| &clip.relative_path == rel)
            .expect("image summary");
        let hash = &summary.hash;
        let expected_rel = format!("{THUMBNAILS_DIR_NAME}/{hash}.webp");
        assert_eq!(
            summary.thumbnail_path.as_deref(),
            Some(expected_rel.as_str())
        );

        let thumbnail_path = cache.thumbnail_path(hash).expect("thumbnail path");
        assert!(thumbnail_path.starts_with(cache.cache_dir()));
        let bytes = fs::read(&thumbnail_path).expect("read generated thumbnail");
        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WEBP");
        let (width, height) = thumbnail_dimensions(&bytes);
        assert!(width <= THUMBNAIL_MAX_DIMENSION);
        assert!(height <= THUMBNAIL_MAX_DIMENSION);
        assert_eq!((width, height), (512, 256));
    }
}

#[test]
fn deleting_an_image_clip_removes_its_thumbnail_and_text_has_no_thumbnail_path() {
    let (_sync_temp, folder, _cache_temp, mut cache, config) = setup_env();
    let image_bytes = encode_format(&TestFormat::Png, 300, 600);
    let image_rel = write_image(&folder, &config, &image_bytes, BASE_TS_MS);

    let text_options = WriteClipOptions {
        created_at_ms: Some(BASE_TS_MS + 1),
        ..WriteClipOptions::default()
    };
    let text_rel = match write_text_history_clip(&folder, &config, "plain text", &text_options)
        .expect("write text clip")
    {
        ClipWriteOutcome::Written(written) => written.relative_path,
        ClipWriteOutcome::SkippedPinned { .. } => panic!("unexpected pinned dedup hit"),
    };

    cache
        .reconcile(&folder, &config)
        .expect("initial reconcile");
    cache.flush_thumbnails().expect("flush thumbnails");

    let overview = cache
        .query_history_overview(&DisplayConfig::default())
        .expect("query overview");
    let image_summary = overview
        .visible_history
        .iter()
        .find(|clip| clip.relative_path == image_rel)
        .expect("image summary");
    let text_summary = overview
        .visible_history
        .iter()
        .find(|clip| clip.relative_path == text_rel)
        .expect("text summary");
    assert_eq!(text_summary.thumbnail_path, None);
    let hash = image_summary.hash.clone();
    let thumbnail_path = cache.thumbnail_path(&hash).expect("thumbnail path");
    let bytes = fs::read(&thumbnail_path).expect("read thumbnail before delete");
    let (width, height) = thumbnail_dimensions(&bytes);
    assert_eq!((width, height), (256, 512));

    let removed_path = folder.root().join(&image_rel);
    assert!(removed_path.is_file());
    fs::remove_file(&removed_path).expect("delete image clip file");
    let report = cache.reconcile(&folder, &config).expect("reconcile delete");
    assert_eq!(report.clips_removed, 1);
    assert!(!thumbnail_path.exists());
    assert!(!folder.root().join(THUMBNAILS_DIR_NAME).exists());
}

#[test]
fn updating_an_image_clip_prunes_old_thumbnail_and_generates_new_one() {
    let (_sync_temp, folder, _cache_temp, mut cache, config) = setup_env();
    let first_bytes = encode_format(&TestFormat::Png, 640, 320);
    let rel = write_image(&folder, &config, &first_bytes, BASE_TS_MS);
    cache
        .reconcile(&folder, &config)
        .expect("initial reconcile");
    cache.flush_thumbnails().expect("flush initial thumbnail");

    let first = cache
        .query_history_overview(&DisplayConfig::default())
        .expect("query overview")
        .visible_history
        .into_iter()
        .find(|clip| clip.relative_path == rel)
        .expect("first summary");
    let first_thumbnail = cache.thumbnail_path(&first.hash).expect("first thumbnail");
    assert!(first_thumbnail.exists());

    let second_bytes = encode_format(&TestFormat::Png, 200, 100);
    fs::write(folder.root().join(&rel), &second_bytes).expect("overwrite image clip");
    let report = cache.reconcile(&folder, &config).expect("reconcile update");
    assert_eq!(report.clips_updated, 1);
    cache.flush_thumbnails().expect("flush new thumbnail");

    let second = cache
        .query_history_overview(&DisplayConfig::default())
        .expect("query overview")
        .visible_history
        .into_iter()
        .find(|clip| clip.relative_path == rel)
        .expect("second summary");
    assert_ne!(second.hash, first.hash);
    assert!(!first_thumbnail.exists());
    let second_thumbnail = cache
        .thumbnail_path(&second.hash)
        .expect("second thumbnail");
    let bytes = fs::read(&second_thumbnail).expect("read new thumbnail");
    assert_eq!(thumbnail_dimensions(&bytes), (200, 100));
    let expected_thumbnail_path = format!("{THUMBNAILS_DIR_NAME}/{}.webp", second.hash);
    assert_eq!(
        second.thumbnail_path.as_deref(),
        Some(expected_thumbnail_path.as_str())
    );
}

#[test]
fn thumbnail_errors_are_isolated_and_trim_memory_succeeds() {
    let (_sync_temp, folder, _cache_temp, mut cache, config) = setup_env();
    cache.trim_memory().expect("trim memory");
    cache.trim_memory().expect("trim memory is repeatable");

    let valid_hash = "a".repeat(64);
    assert_eq!(
        cache
            .thumbnail_path(&valid_hash)
            .expect("valid thumbnail path"),
        cache
            .cache_dir()
            .join(THUMBNAILS_DIR_NAME)
            .join(format!("{valid_hash}.webp"))
    );
    for invalid in ["", "../escape", "zzzz", &"a".repeat(129)] {
        assert!(matches!(
            cache.thumbnail_path(invalid),
            Err(FoldclipError::InvalidInput(_))
        ));
    }

    let bad_source = folder.root().join("bad.png");
    fs::write(&bad_source, b"not a real image").expect("write bad image source");
    let bad_hash = "b".repeat(64);
    cache
        .enqueue_thumbnail(&bad_source, &bad_hash, &config)
        .expect("enqueue invalid image");
    cache
        .flush_thumbnails()
        .expect("worker survives decode failure");
    assert!(!cache.thumbnail_path(&bad_hash).expect("bad path").exists());

    let valid_bytes = encode_format(&TestFormat::WebP, 500, 500);
    let options = WriteClipOptions {
        created_at_ms: Some(BASE_TS_MS),
        ..WriteClipOptions::default()
    };
    let written = match write_image_history_clip(&folder, &config, &valid_bytes, &options)
        .expect("write valid clip")
    {
        ClipWriteOutcome::Written(written) => written,
        ClipWriteOutcome::SkippedPinned { .. } => panic!("unexpected pinned dedup hit"),
    };
    cache
        .reconcile(&folder, &config)
        .expect("reconcile valid clip");
    cache.flush_thumbnails().expect("flush after bad job");
    let generated = cache
        .generate_thumbnail(
            &folder.root().join(&written.relative_path),
            &written.hash,
            &config,
        )
        .expect("synchronous thumbnail generation");
    assert!(generated.is_file());
    assert!(cache.thumbnail_path(&written.hash).expect("path").is_file());
}

#[test]
fn generate_thumbnail_rejects_sources_over_configured_limit() {
    let (_sync_temp, folder, _cache_temp, cache, mut config) = setup_env();
    config.history.max_image_size_mb = 1;
    let source = folder.root().join("oversized.png");
    let bytes = vec![0u8; 2 * 1024 * 1024];
    fs::write(&source, &bytes).expect("write oversized source");

    let hash = "c".repeat(64);
    assert!(matches!(
        cache.generate_thumbnail(&source, &hash, &config),
        Err(FoldclipError::PayloadTooLarge { .. })
    ));
    assert!(!cache.thumbnail_path(&hash).expect("path").exists());
}

#[test]
fn stale_thumbnail_job_is_skipped_after_source_changes() {
    let (_sync_temp, folder, _cache_temp, mut cache, config) = setup_env();
    let bytes = encode_format(&TestFormat::Png, 64, 64);
    let written = match write_image_history_clip(
        &folder,
        &config,
        &bytes,
        &WriteClipOptions {
            created_at_ms: Some(BASE_TS_MS),
            ..WriteClipOptions::default()
        },
    )
    .expect("write image clip")
    {
        ClipWriteOutcome::Written(written) => written,
        ClipWriteOutcome::SkippedPinned { .. } => panic!("unexpected pinned dedup hit"),
    };
    cache
        .reconcile(&folder, &config)
        .expect("reconcile image clip");

    let source = folder.root().join(&written.relative_path);
    let replacement = encode_format(&TestFormat::Png, 32, 32);
    fs::write(&source, &replacement).expect("replace source before flush");

    cache.flush_thumbnails().expect("flush stale job");
    assert!(!cache.thumbnail_path(&written.hash).expect("path").exists());
}

#[test]
fn opening_an_existing_cache_backfills_missing_thumbnails() {
    let (_sync_temp, folder, cache_temp, mut cache, config) = setup_env();
    let bytes = encode_format(&TestFormat::Png, 48, 48);
    let written = match write_image_history_clip(
        &folder,
        &config,
        &bytes,
        &WriteClipOptions {
            created_at_ms: Some(BASE_TS_MS),
            ..WriteClipOptions::default()
        },
    )
    .expect("write image clip")
    {
        ClipWriteOutcome::Written(written) => written,
        ClipWriteOutcome::SkippedPinned { .. } => panic!("unexpected pinned dedup hit"),
    };
    cache
        .reconcile(&folder, &config)
        .expect("initial reconcile");
    cache.flush_thumbnails().expect("initial flush");
    let thumbnail = cache.thumbnail_path(&written.hash).expect("thumbnail path");
    fs::remove_file(&thumbnail).expect("remove thumbnail");

    let mut reopened = LocalCache::open(&folder, cache_temp.path()).expect("reopen cache");
    reopened
        .reconcile(&folder, &config)
        .expect("reconcile without changes");
    reopened.flush_thumbnails().expect("backfill flush");
    assert!(thumbnail.is_file());
}
