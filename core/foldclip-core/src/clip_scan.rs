//! Read-only compatibility parsing and directory scanning for `History Clip` and `Pinned Clip`
//! files, including manually placed user files.

use std::fs::{self, File};
use std::io::{self, ErrorKind, Read};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::clip::{
    blake3_file_hex, current_utc_millis, format_utc_date_and_time, is_ignorable_sync_entry,
    is_supported_image_extension, is_supported_text_extension, non_empty_trimmed,
    parse_history_relative_path, parse_pinned_relative_path, to_posix_relative_path, BYTES_PER_MIB,
    HASH_READ_BUFFER_SIZE,
};
use crate::config::SyncConfig;
use crate::error::FoldclipError;
use crate::image_meta::{inspect_image_file, ImageFormat};
use crate::local_cache::{LARGE_TEXT_INDEX_THRESHOLD_BYTES, MAX_LARGE_TEXT_INDEX_BYTES};
use crate::model::{ClipKind, ClipZone};
use crate::sidecar::{is_sidecar_path, read_sidecar, sidecar_path_for};
use crate::sync_folder::{
    is_syncthing_conflict, should_ignore_path, SyncFolder, HISTORY_DIR_NAME, PINNED_DIR_NAME,
};

/// Maximum UTF-8 bytes retained for `ParsedClip::preview_text` during read-only scans.
/// Keeps list/scan memory usage bounded for large text files (up to 10 MiB) while providing
/// enough context for summary previews.
const MAX_PREVIEW_BYTES: usize = 512;

/// Controls how `inspect_text_file` collects FTS5 index text during streaming read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextIndexCollection {
    Skip,
    CollectBounded,
}

/// Parsed `Clip` metadata together with bounded UTF-8 text ready for FTS5 indexing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IndexedClipData {
    pub parsed: ParsedClip,
    pub indexed_text: String,
}

/// Origin of the resolved `created_at_ms` timestamp for a parsed `Clip`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimestampSource {
    /// Parsed from a standard `history/` or `pinned/` filename.
    Filename,
    /// Loaded from a paired `.meta.toml` `Sidecar`.
    Sidecar,
    /// Derived from the filesystem modification timestamp (`mtime`).
    ModifiedTime,
    /// Fallback to discovery time when no valid timestamp metadata exists.
    DiscoveredAt,
}

/// Read-only metadata extracted from a standard or manually placed `Clip` file on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedClip {
    /// Storage zone containing the clip (`history/` or `pinned/`).
    pub zone: ClipZone,
    /// Text or image payload kind.
    pub kind: ClipKind,
    /// Path relative to the `Sync Folder` root (POSIX `/` separators).
    pub relative_path: String,
    /// Optional relative path of a readable paired `.meta.toml` `Sidecar`.
    pub sidecar_relative_path: Option<String>,
    /// Whether `relative_path` matches the standard UTC timestamp + hash filename layout.
    pub is_standard_filename: bool,
    /// Full 64-character lowercase BLAKE3 hex digest.
    pub hash: String,
    /// Resolved UTC creation timestamp in milliseconds since the Unix epoch.
    pub created_at_ms: i64,
    /// Tier of the three-level timestamp fallback that produced `created_at_ms`.
    pub timestamp_source: TimestampSource,
    /// Bounded UTF-8 preview snippet for text clips (empty for image clips).
    pub preview_text: String,
    /// File size on disk in bytes.
    pub byte_size: u64,
    /// Optional source application bundle ID or Android package name from `Sidecar`.
    pub source_app: Option<String>,
    /// Optional human-readable source application name from `Sidecar`.
    pub source_app_name: Option<String>,
    /// Optional originating device name from `Sidecar`.
    pub device: Option<String>,
    /// Image width in pixels when `kind == ClipKind::Image`.
    pub image_width: Option<u32>,
    /// Image height in pixels when `kind == ClipKind::Image`.
    pub image_height: Option<u32>,
}

/// Classification for non-fatal warnings emitted while scanning `history/` or `pinned/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClipWarningKind {
    /// A text-extension file contained invalid UTF-8 bytes.
    InvalidUtf8,
    /// A clip file exceeded the configured byte limit.
    PayloadTooLarge,
    /// An image-extension file failed magic header or dimension validation.
    InvalidImage,
    /// A paired `.meta.toml` `Sidecar` was malformed and ignored.
    InvalidSidecar,
    /// A file could not be read due to an underlying I/O error.
    UnreadableFile,
}

/// Non-fatal warning emitted for an unreadable, invalid, or oversized file during scanning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipScanWarning {
    /// Path relative to the `Sync Folder` root (POSIX `/` separators).
    pub relative_path: String,
    /// Category of the scan warning.
    pub kind: ClipWarningKind,
    /// Human-readable diagnostic message.
    pub message: String,
}

/// Result of scanning `history/` and/or `pinned/` for standard and manually placed `Clip` files.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClipScanResult {
    /// Validated `Clip` entries sorted by zone/timestamp.
    pub clips: Vec<ParsedClip>,
    /// Non-fatal warnings for invalid, oversized, or unreadable files encountered during scan.
    pub warnings: Vec<ClipScanWarning>,
}

/// Inspects a single standard or manually placed `Clip` file in `history/` or `pinned/`.
///
/// This function is strictly read-only: it never renames, moves, or modifies any file on disk.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidPath`] if `relative_path` escapes `history/` or `pinned/`,
/// is an ignored/`Sidecar`/conflict path, or uses an unsupported extension;
/// [`FoldclipError::NotFound`] if the target file does not exist;
/// [`FoldclipError::PayloadTooLarge`] if the file exceeds configured text/image limits;
/// [`FoldclipError::InvalidUtf8`] if a text file is not valid UTF-8;
/// [`FoldclipError::InvalidImage`] if an image file fails magic-header or dimension checks; or
/// [`FoldclipError::Io`] on filesystem read failures.
pub fn inspect_clip_file(
    folder: &SyncFolder,
    config: &SyncConfig,
    relative_path: &Path,
) -> Result<ParsedClip, FoldclipError> {
    inspect_clip_file_inner(
        folder,
        config,
        relative_path,
        None,
        TextIndexCollection::Skip,
    )
    .map(|data| data.parsed)
}

pub(crate) fn inspect_clip_for_index(
    folder: &SyncFolder,
    config: &SyncConfig,
    relative_path: &Path,
    warnings: Option<&mut Vec<ClipScanWarning>>,
) -> Result<IndexedClipData, FoldclipError> {
    inspect_clip_file_inner(
        folder,
        config,
        relative_path,
        warnings,
        TextIndexCollection::CollectBounded,
    )
}

/// Scans a single storage zone (`history/` or `pinned/`) in read-only mode.
///
/// Recognizes both standard-named clips and manually placed user files matching the text/image
/// whitelists, leaving all files untouched on disk.
///
/// # Errors
///
/// Returns [`FoldclipError::Io`] if directory traversal itself fails. Individual invalid,
/// oversized, or unreadable files are recorded in [`ClipScanResult::warnings`].
pub fn scan_zone_clips(
    folder: &SyncFolder,
    config: &SyncConfig,
    zone: ClipZone,
) -> Result<ClipScanResult, FoldclipError> {
    let mut result = ClipScanResult::default();
    let (zone_dir, zone_rel) = match zone {
        ClipZone::History => (folder.history_dir(), PathBuf::from(HISTORY_DIR_NAME)),
        ClipZone::Pinned => (folder.pinned_dir(), PathBuf::from(PINNED_DIR_NAME)),
    };
    if !zone_dir.exists() {
        return Ok(result);
    }

    scan_dir_recursive(folder, config, &zone_dir, &zone_rel, &mut result)?;
    sort_parsed_clips(&mut result.clips);
    Ok(result)
}

/// Scans both `pinned/` and `history/` in read-only mode, returning `Pinned Clip` items first.
///
/// # Errors
///
/// Returns [`FoldclipError::Io`] if directory traversal fails.
pub fn scan_clips(
    folder: &SyncFolder,
    config: &SyncConfig,
) -> Result<ClipScanResult, FoldclipError> {
    let pinned = scan_zone_clips(folder, config, ClipZone::Pinned)?;
    let history = scan_zone_clips(folder, config, ClipZone::History)?;

    let mut clips = Vec::with_capacity(pinned.clips.len() + history.clips.len());
    clips.extend(pinned.clips);
    clips.extend(history.clips);

    let mut warnings = Vec::with_capacity(pinned.warnings.len() + history.warnings.len());
    warnings.extend(pinned.warnings);
    warnings.extend(history.warnings);

    Ok(ClipScanResult { clips, warnings })
}

pub(crate) fn validate_clip_zone_relative_path(
    relative_path: &Path,
) -> Result<(ClipZone, PathBuf), FoldclipError> {
    let mut segments = Vec::new();
    for component in relative_path.components() {
        match component {
            Component::Normal(segment) => segments.push(segment.to_os_string()),
            Component::CurDir => {
                return Err(FoldclipError::InvalidPath(format!(
                    "clip path must not contain '.' components: {}",
                    relative_path.display()
                )));
            }
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(FoldclipError::InvalidPath(format!(
                    "clip path must be relative to the sync folder without '..': {}",
                    relative_path.display()
                )));
            }
        }
    }

    if segments.len() < 2 {
        return Err(FoldclipError::InvalidPath(format!(
            "clip path must point to a file under history/ or pinned/: {}",
            relative_path.display()
        )));
    }

    let zone = if segments[0] == HISTORY_DIR_NAME {
        ClipZone::History
    } else if segments[0] == PINNED_DIR_NAME {
        ClipZone::Pinned
    } else {
        return Err(FoldclipError::InvalidPath(format!(
            "clip path must start with '{HISTORY_DIR_NAME}/' or '{PINNED_DIR_NAME}/': {}",
            relative_path.display()
        )));
    };

    let normalized: PathBuf = segments.into_iter().collect();

    if is_ignorable_sync_entry(&normalized) {
        return Err(FoldclipError::InvalidPath(format!(
            "ignored, sidecar, or conflict path is not a clip file: {}",
            normalized.display()
        )));
    }

    Ok((zone, normalized))
}

fn scan_dir_recursive(
    folder: &SyncFolder,
    config: &SyncConfig,
    dir_abs: &Path,
    dir_rel: &Path,
    result: &mut ClipScanResult,
) -> Result<(), FoldclipError> {
    let mut entries: Vec<_> = fs::read_dir(dir_abs)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());

    for entry in entries {
        let rel_path = dir_rel.join(entry.file_name());
        if should_ignore_path(&rel_path) {
            continue;
        }

        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            scan_dir_recursive(folder, config, &entry.path(), &rel_path, result)?;
            continue;
        }
        if !file_type.is_file() || is_sidecar_path(&rel_path) || is_syncthing_conflict(&rel_path) {
            continue;
        }

        let Some(ext) = rel_path.extension().and_then(|ext| ext.to_str()) else {
            continue;
        };
        if !is_supported_text_extension(ext) && !is_supported_image_extension(ext) {
            continue;
        }

        match inspect_clip_file_inner(
            folder,
            config,
            &rel_path,
            Some(&mut result.warnings),
            TextIndexCollection::Skip,
        ) {
            Ok(data) => result.clips.push(data.parsed),
            Err(err) => {
                if let Some(warning) = error_to_scan_warning(&rel_path, &err) {
                    result.warnings.push(warning);
                }
            }
        }
    }

    Ok(())
}

fn error_to_scan_warning(rel_path: &Path, err: &FoldclipError) -> Option<ClipScanWarning> {
    let kind = match err {
        FoldclipError::InvalidUtf8 { .. } => ClipWarningKind::InvalidUtf8,
        FoldclipError::PayloadTooLarge { .. } => ClipWarningKind::PayloadTooLarge,
        FoldclipError::InvalidImage(_) => ClipWarningKind::InvalidImage,
        FoldclipError::Io(_) => ClipWarningKind::UnreadableFile,
        _ => return None,
    };

    Some(ClipScanWarning {
        relative_path: to_posix_relative_path(rel_path),
        kind,
        message: err.to_string(),
    })
}

fn inspect_clip_file_inner(
    folder: &SyncFolder,
    config: &SyncConfig,
    relative_path: &Path,
    warnings: Option<&mut Vec<ClipScanWarning>>,
    index_collection: TextIndexCollection,
) -> Result<IndexedClipData, FoldclipError> {
    let (zone, normalized_rel) = validate_clip_zone_relative_path(relative_path)?;
    let posix_rel = to_posix_relative_path(&normalized_rel);
    let abs_path = folder.root().join(&normalized_rel);

    let metadata = match fs::symlink_metadata(&abs_path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            return Err(FoldclipError::NotFound(format!("clip file {posix_rel}")));
        }
        Err(err) => return Err(FoldclipError::Io(err)),
    };
    if !metadata.is_file() {
        return Err(FoldclipError::InvalidPath(format!(
            "clip path is not a regular file: {posix_rel}"
        )));
    }

    let ext = normalized_rel
        .extension()
        .and_then(|ext| ext.to_str())
        .ok_or_else(|| {
            FoldclipError::InvalidPath(format!("clip path has no file extension: {posix_rel}"))
        })?;
    let kind = if is_supported_text_extension(ext) {
        ClipKind::Text
    } else if is_supported_image_extension(ext) {
        ClipKind::Image
    } else {
        return Err(FoldclipError::InvalidPath(format!(
            "unsupported clip extension '.{ext}': {posix_rel}"
        )));
    };

    let byte_size = metadata.len();
    let max_mb = match kind {
        ClipKind::Text => config.history.max_text_size_mb,
        ClipKind::Image => config.history.max_image_size_mb,
    };
    let max_bytes = u64::from(max_mb).saturating_mul(BYTES_PER_MIB);
    if byte_size > max_bytes {
        return Err(FoldclipError::PayloadTooLarge {
            kind,
            byte_size,
            max_bytes,
        });
    }

    let (hash, preview_text, indexed_text, image_width, image_height) = match kind {
        ClipKind::Text => {
            let index_mode = match index_collection {
                TextIndexCollection::Skip => TextIndexMode::Skip,
                TextIndexCollection::CollectBounded => {
                    if byte_size > LARGE_TEXT_INDEX_THRESHOLD_BYTES {
                        TextIndexMode::Bounded(MAX_LARGE_TEXT_INDEX_BYTES)
                    } else {
                        TextIndexMode::Full
                    }
                }
            };
            let (hash, preview, indexed) = inspect_text_file(&abs_path, index_mode)?;
            (hash, preview, indexed, None, None)
        }
        ClipKind::Image => {
            let image_meta = inspect_image_file(&abs_path)?;
            if !matches_image_extension(ext, image_meta.format) {
                return Err(FoldclipError::InvalidImage(format!(
                    "file extension '.{ext}' does not match detected {:?} image header",
                    image_meta.format
                )));
            }
            let hash = blake3_file_hex(&abs_path)?;
            (
                hash,
                String::new(),
                String::new(),
                Some(image_meta.width),
                Some(image_meta.height),
            )
        }
    };

    let filename_ts = match zone {
        ClipZone::History => {
            parse_history_relative_path(&normalized_rel).map(|parsed| parsed.created_at_ms)
        }
        ClipZone::Pinned => {
            parse_pinned_relative_path(&normalized_rel).map(|parsed| parsed.created_at_ms)
        }
    }
    .filter(|ts| format_utc_date_and_time(*ts).is_ok());

    let sidecar_abs = sidecar_path_for(&abs_path)?;
    let mut sidecar_relative_path = None;
    let mut sidecar_ts = None;
    let mut source_app = None;
    let mut source_app_name = None;
    let mut device = None;

    if let Ok(sidecar_meta) = fs::symlink_metadata(&sidecar_abs) {
        if sidecar_meta.is_file() {
            let sidecar_rel = sidecar_path_for(&normalized_rel)
                .map(|rel| to_posix_relative_path(&rel))
                .unwrap_or_else(|_| format!("{posix_rel}.meta.toml"));
            match read_sidecar(&sidecar_abs) {
                Ok(parsed_sidecar) => {
                    sidecar_relative_path = Some(sidecar_rel.clone());
                    if format_utc_date_and_time(parsed_sidecar.created_at_ms).is_ok() {
                        sidecar_ts = Some(parsed_sidecar.created_at_ms);
                    } else if let Some(warning_list) = warnings {
                        warning_list.push(ClipScanWarning {
                            relative_path: sidecar_rel,
                            kind: ClipWarningKind::InvalidSidecar,
                            message: format!(
                                "invalid sidecar created_at_ms timestamp: {}",
                                parsed_sidecar.created_at_ms
                            ),
                        });
                    }
                    source_app = non_empty_trimmed(parsed_sidecar.source_app.as_deref());
                    source_app_name = non_empty_trimmed(parsed_sidecar.source_app_name.as_deref());
                    device = non_empty_trimmed(parsed_sidecar.device.as_deref());
                }
                Err(err) => {
                    if let Some(warning_list) = warnings {
                        warning_list.push(ClipScanWarning {
                            relative_path: sidecar_rel,
                            kind: ClipWarningKind::InvalidSidecar,
                            message: err.to_string(),
                        });
                    }
                }
            }
        }
    }

    let mtime_ts = metadata
        .modified()
        .ok()
        .and_then(system_time_to_utc_millis)
        .filter(|ts| format_utc_date_and_time(*ts).is_ok());

    let (created_at_ms, timestamp_source) = if let Some(ts) = filename_ts {
        (ts, TimestampSource::Filename)
    } else if let Some(ts) = sidecar_ts {
        (ts, TimestampSource::Sidecar)
    } else if let Some(ts) = mtime_ts {
        (ts, TimestampSource::ModifiedTime)
    } else {
        (current_utc_millis()?, TimestampSource::DiscoveredAt)
    };

    Ok(IndexedClipData {
        parsed: ParsedClip {
            zone,
            kind,
            relative_path: posix_rel,
            sidecar_relative_path,
            is_standard_filename: filename_ts.is_some(),
            hash,
            created_at_ms,
            timestamp_source,
            preview_text,
            byte_size,
            source_app,
            source_app_name,
            device,
            image_width,
            image_height,
        },
        indexed_text,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TextIndexMode {
    Skip,
    Bounded(usize),
    Full,
}

fn inspect_text_file(
    path: &Path,
    index_mode: TextIndexMode,
) -> Result<(String, String, String), FoldclipError> {
    let mut file = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = [0u8; HASH_READ_BUFFER_SIZE];
    let mut pending_utf8 = Vec::with_capacity(4);
    let mut preview = String::new();
    let mut indexed = String::new();
    let mut preview_capped = false;
    let mut indexed_capped = matches!(index_mode, TextIndexMode::Skip);

    let mut push_valid = |valid: &str| {
        if !preview_capped {
            preview_capped = append_bounded_utf8(&mut preview, valid, MAX_PREVIEW_BYTES);
        }
        if !indexed_capped {
            match index_mode {
                TextIndexMode::Skip => {}
                TextIndexMode::Bounded(limit) => {
                    indexed_capped = append_bounded_utf8(&mut indexed, valid, limit);
                }
                TextIndexMode::Full => indexed.push_str(valid),
            }
        }
    };

    loop {
        let read_bytes = file.read(&mut buf)?;
        if read_bytes == 0 {
            break;
        }
        let chunk = &buf[..read_bytes];
        hasher.update(chunk);

        let mut rest = chunk;
        while !pending_utf8.is_empty() && !rest.is_empty() {
            pending_utf8.push(rest[0]);
            rest = &rest[1..];
            match std::str::from_utf8(&pending_utf8) {
                Ok(valid) => {
                    push_valid(valid);
                    pending_utf8.clear();
                }
                Err(err) if err.error_len().is_some() => {
                    return Err(FoldclipError::InvalidUtf8 {
                        path: path.to_path_buf(),
                        source: io::Error::new(ErrorKind::InvalidData, err),
                    });
                }
                Err(_) => {}
            }
        }

        if rest.is_empty() {
            continue;
        }

        match std::str::from_utf8(rest) {
            Ok(valid) => push_valid(valid),
            Err(err) => {
                if let Ok(valid_prefix) = std::str::from_utf8(&rest[..err.valid_up_to()]) {
                    push_valid(valid_prefix);
                }
                if err.error_len().is_some() {
                    return Err(FoldclipError::InvalidUtf8 {
                        path: path.to_path_buf(),
                        source: io::Error::new(ErrorKind::InvalidData, err),
                    });
                }
                pending_utf8.extend_from_slice(&rest[err.valid_up_to()..]);
            }
        }
    }

    if !pending_utf8.is_empty() {
        let err = std::str::from_utf8(&pending_utf8)
            .expect_err("non-empty pending UTF-8 tail cannot be valid UTF-8");
        return Err(FoldclipError::InvalidUtf8 {
            path: path.to_path_buf(),
            source: io::Error::new(ErrorKind::InvalidData, err),
        });
    }

    Ok((hasher.finalize().to_hex().to_string(), preview, indexed))
}

/// Appends up to `max_bytes` total bytes onto `target` on a UTF-8 char boundary.
///
/// Returns `true` once `target` has reached its byte budget (including when the next char cannot
/// fit without exceeding `max_bytes`), so callers stop appending subsequent chunks instead of
/// skipping over a multi-byte char and concatenating later ASCII bytes.
pub(crate) fn append_bounded_utf8(target: &mut String, text: &str, max_bytes: usize) -> bool {
    let remaining = max_bytes.saturating_sub(target.len());
    if remaining == 0 {
        return true;
    }
    if text.is_empty() {
        return false;
    }
    if text.len() <= remaining {
        target.push_str(text);
        return target.len() >= max_bytes;
    }
    let mut end = remaining;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    target.push_str(&text[..end]);
    true
}

fn system_time_to_utc_millis(time: SystemTime) -> Option<i64> {
    let elapsed = time.duration_since(UNIX_EPOCH).ok()?;
    i64::try_from(elapsed.as_millis()).ok()
}

fn matches_image_extension(ext: &str, format: ImageFormat) -> bool {
    match format {
        ImageFormat::Png => ext.eq_ignore_ascii_case("png"),
        ImageFormat::Jpeg => ext.eq_ignore_ascii_case("jpg") || ext.eq_ignore_ascii_case("jpeg"),
        ImageFormat::Webp => ext.eq_ignore_ascii_case("webp"),
        ImageFormat::Gif => ext.eq_ignore_ascii_case("gif"),
    }
}

fn sort_parsed_clips(clips: &mut [ParsedClip]) {
    clips.sort_by(|a, b| {
        b.created_at_ms
            .cmp(&a.created_at_ms)
            .then_with(|| a.relative_path.cmp(&b.relative_path))
    });
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use tempfile::TempDir;

    use super::*;
    use crate::clip::{
        blake3_hex, write_text_history_clip, ClipWriteOutcome, SidecarOption, WriteClipOptions,
    };
    use crate::model::SidecarMetadata;
    use crate::sidecar::write_sidecar;
    use crate::sync_folder::atomic_write;

    fn sample_png_bytes(width: u32, height: u32) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        out.extend_from_slice(&13u32.to_be_bytes());
        out.extend_from_slice(b"IHDR");
        out.extend_from_slice(&width.to_be_bytes());
        out.extend_from_slice(&height.to_be_bytes());
        out.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
        out
    }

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
                        to_posix_relative_path(rel),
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
        let folder =
            SyncFolder::init(temp.path().join(".config/foldclip")).expect("init sync folder");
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
        let mut payload = vec![b'a'; HASH_READ_BUFFER_SIZE - 2];
        payload.extend_from_slice("🚀".as_bytes());
        payload.extend_from_slice(b"tail");
        let manual_path = folder.history_dir().join("large_utf8.txt");
        atomic_write(&manual_path, &payload).expect("write cross-boundary utf8");

        let parsed = inspect_clip_file(&folder, &config, Path::new("history/large_utf8.txt"))
            .expect("inspect cross-boundary utf8");
        assert_eq!(parsed.hash, blake3_hex(&payload));
        assert_eq!(parsed.byte_size, u64::try_from(payload.len()).expect("len"));
        assert!(parsed.preview_text.len() <= MAX_PREVIEW_BYTES);
        assert_eq!(parsed.preview_text, "a".repeat(MAX_PREVIEW_BYTES));

        // Verify preview truncation respects UTF-8 character boundaries when an emoji crosses MAX_PREVIEW_BYTES.
        let mut boundary_preview_payload = "a".repeat(MAX_PREVIEW_BYTES - 2);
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
            "a".repeat(MAX_PREVIEW_BYTES - 2)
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
}
