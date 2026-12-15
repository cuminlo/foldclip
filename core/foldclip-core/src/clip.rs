//! UTC clip path naming, streaming BLAKE3 hashing, deduplication, and `History Clip` / `Pinned Clip`
//! disk operations.

use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::clip_scan::{inspect_clip_file, validate_clip_zone_relative_path};
use crate::config::SyncConfig;
use crate::error::FoldclipError;
use crate::image_meta::inspect_image;
use crate::model::{ClipKind, ClipZone, SidecarMetadata};
use crate::sidecar::{is_sidecar_path, sidecar_path_for, write_sidecar};
use crate::sync_folder::{
    atomic_write, is_syncthing_conflict, should_ignore_path, SyncFolder, HISTORY_DIR_NAME,
    PINNED_DIR_NAME,
};

/// Number of lowercase hexadecimal characters used in clip filenames.
pub const HASH_PREFIX_LEN: usize = 8;

pub(crate) const BYTES_PER_MIB: u64 = 1024 * 1024;
pub(crate) const HASH_READ_BUFFER_SIZE: usize = 64 * 1024;
const MS_PER_DAY: i64 = 86_400_000;
const MIN_YEAR: i64 = 1970;
const MAX_YEAR: i64 = 9999;

const TEXT_EXTENSIONS: &[&str] = &["txt", "md", "json", "yaml", "yml", "toml", "csv", "log"];
const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "gif"];

/// Source application and device context recorded in an optional `Sidecar`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClipOrigin {
    /// Source application bundle ID or Android package name.
    pub source_app: Option<String>,
    /// Human-readable source application name.
    pub source_app_name: Option<String>,
    /// Originating device name.
    pub device: Option<String>,
}

impl ClipOrigin {
    /// Returns `true` when no origin metadata fields contain non-whitespace characters.
    pub fn is_empty(&self) -> bool {
        non_empty_trimmed(self.source_app.as_deref()).is_none()
            && non_empty_trimmed(self.source_app_name.as_deref()).is_none()
            && non_empty_trimmed(self.device.as_deref()).is_none()
    }
}

pub(crate) fn non_empty_trimmed(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// Controls whether a `Sidecar` (`.meta.toml`) file is persisted alongside a `Clip`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum SidecarOption {
    /// Do not write a `.meta.toml` sidecar file.
    #[default]
    Disabled,
    /// Write a `.meta.toml` sidecar file when the origin contains at least one field.
    Enabled(ClipOrigin),
}

/// Options for writing a `History Clip`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WriteClipOptions {
    /// Explicit UTC creation timestamp in milliseconds since Unix epoch (`None` uses current time).
    pub created_at_ms: Option<i64>,
    /// Whether and what `Sidecar` metadata to write alongside the clip.
    pub sidecar: SidecarOption,
}

/// Metadata describing a newly persisted `History Clip`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WrittenClip {
    /// Path relative to the `Sync Folder` root (POSIX `/` separators).
    pub relative_path: String,
    /// Optional relative path of the written `.meta.toml` `Sidecar`.
    pub sidecar_relative_path: Option<String>,
    /// Text or image payload kind.
    pub kind: ClipKind,
    /// Full 64-character lowercase BLAKE3 hex digest.
    pub hash: String,
    /// UTC creation timestamp in milliseconds since the Unix epoch.
    pub created_at_ms: i64,
    /// Payload size in bytes on disk.
    pub byte_size: u64,
    /// Image width in pixels when `kind == ClipKind::Image`.
    pub image_width: Option<u32>,
    /// Image height in pixels when `kind == ClipKind::Image`.
    pub image_height: Option<u32>,
    /// Relative paths of older duplicate `History Clip` files removed after verification.
    pub replaced_paths: Vec<String>,
}

/// Result of attempting to write a `History Clip` with deduplication.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ClipWriteOutcome {
    /// The clip was written (and verified) into `history/`.
    Written(WrittenClip),
    /// An identical payload already exists in `pinned/`; writing was skipped.
    SkippedPinned {
        /// Relative path of the existing `Pinned Clip` (POSIX `/` separators).
        existing_relative_path: String,
        /// Full 64-character lowercase BLAKE3 hex digest.
        hash: String,
    },
}

/// Result of atomically moving a `Clip` (and optional `Sidecar`) between `history/` and `pinned/`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MovedClip {
    /// Original path relative to the `Sync Folder` root (POSIX `/` separators).
    pub from_relative_path: String,
    /// Destination path relative to the `Sync Folder` root (POSIX `/` separators).
    pub to_relative_path: String,
    /// Original relative path of the paired `.meta.toml` `Sidecar`, if one existed.
    pub from_sidecar_relative_path: Option<String>,
    /// Destination relative path of the moved `.meta.toml` `Sidecar`, if one existed.
    pub to_sidecar_relative_path: Option<String>,
    /// Destination storage zone (`ClipZone::Pinned` or `ClipZone::History`).
    pub zone: ClipZone,
    /// Text or image payload kind.
    pub kind: ClipKind,
    /// Full 64-character lowercase BLAKE3 hex digest.
    pub hash: String,
    /// UTC creation timestamp in milliseconds since the Unix epoch.
    pub created_at_ms: i64,
    /// Payload size in bytes on disk.
    pub byte_size: u64,
}

/// Components parsed from a standard `history/YYYY-MM-DD/<HHMMSSmmm>_<hash8>.<ext>` path.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ParsedHistoryFilename {
    /// UTC timestamp in milliseconds since the Unix epoch.
    pub created_at_ms: i64,
    /// 8-character lowercase BLAKE3 hex prefix.
    pub hash8: String,
    /// File extension without leading dot.
    pub extension: String,
}

/// Components parsed from a standard `<YYYYMMDDTHHMMSSmmmZ>_<hash8>.<ext>` filename.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ParsedPinnedFilename {
    /// UTC timestamp in milliseconds since the Unix epoch.
    pub created_at_ms: i64,
    /// 8-character lowercase BLAKE3 hex prefix.
    pub hash8: String,
    /// File extension without leading dot.
    pub extension: String,
}

struct ClipPayload<'a> {
    kind: ClipKind,
    bytes: &'a [u8],
    extension: &'a str,
    image_width: Option<u32>,
    image_height: Option<u32>,
}

/// Computes the 64-character lowercase BLAKE3 hex digest of `bytes`.
pub fn blake3_hex(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

/// Returns the leading 8-byte prefix of a BLAKE3 hex digest (safe on short strings).
pub fn hash_prefix8(full_hash: &str) -> &str {
    if full_hash.len() <= HASH_PREFIX_LEN {
        return full_hash;
    }
    let mut end = HASH_PREFIX_LEN;
    while !full_hash.is_char_boundary(end) {
        end -= 1;
    }
    &full_hash[..end]
}

/// Returns `true` if `ext` (without leading dot) is a recognized plain-text clip extension.
pub fn is_supported_text_extension(ext: &str) -> bool {
    TEXT_EXTENSIONS
        .iter()
        .any(|candidate| ext.eq_ignore_ascii_case(candidate))
}

/// Returns `true` if `ext` (without leading dot) is a recognized image clip extension.
pub fn is_supported_image_extension(ext: &str) -> bool {
    IMAGE_EXTENSIONS
        .iter()
        .any(|candidate| ext.eq_ignore_ascii_case(candidate))
}

/// Formats `created_at_ms` (UTC milliseconds since Unix epoch) into `("YYYY-MM-DD", "HHMMSSmmm")`.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidTimestamp`] if `created_at_ms` is negative or falls outside
/// years `1970..=9999`.
pub fn format_utc_date_and_time(created_at_ms: i64) -> Result<(String, String), FoldclipError> {
    let (year, month, day, time) = utc_date_parts_and_time(created_at_ms)?;
    let date = format!("{year:04}-{month:02}-{day:02}");
    Ok((date, time))
}

fn utc_date_parts_and_time(created_at_ms: i64) -> Result<(i64, u32, u32, String), FoldclipError> {
    if created_at_ms < 0 {
        return Err(FoldclipError::InvalidTimestamp(created_at_ms));
    }

    let total_days = created_at_ms / MS_PER_DAY;
    let ms_of_day = created_at_ms % MS_PER_DAY;
    let (year, month, day) = civil_from_days(total_days);
    if !(MIN_YEAR..=MAX_YEAR).contains(&year) {
        return Err(FoldclipError::InvalidTimestamp(created_at_ms));
    }

    let hour = ms_of_day / 3_600_000;
    let rem = ms_of_day % 3_600_000;
    let minute = rem / 60_000;
    let rem = rem % 60_000;
    let second = rem / 1_000;
    let millis = rem % 1_000;

    let time = format!("{hour:02}{minute:02}{second:02}{millis:03}");
    Ok((year, month, day, time))
}

/// Builds the standard relative path `history/YYYY-MM-DD/<HHMMSSmmm>_<hash8>.<ext>`.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidTimestamp`] when `created_at_ms` is invalid, or
/// [`FoldclipError::InvalidPath`] when `ext` is empty/non-alphanumeric or `full_hash` does not
/// begin with 8 lowercase hexadecimal characters.
pub fn history_relative_path(
    created_at_ms: i64,
    full_hash: &str,
    ext: &str,
) -> Result<PathBuf, FoldclipError> {
    let (clean_ext, hash8) = validate_clip_extension_and_hash8(full_hash, ext)?;
    let (date_str, time_str) = format_utc_date_and_time(created_at_ms)?;
    let file_name = format!("{time_str}_{hash8}.{clean_ext}");
    Ok(Path::new(HISTORY_DIR_NAME).join(date_str).join(file_name))
}

/// Builds the standard relative path `pinned/<YYYYMMDDTHHMMSSmmmZ>_<hash8>.<ext>`.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidTimestamp`] when `created_at_ms` is invalid, or
/// [`FoldclipError::InvalidPath`] when `ext` is empty/non-alphanumeric or `full_hash` does not
/// begin with 8 lowercase hexadecimal characters.
pub fn pinned_relative_path(
    created_at_ms: i64,
    full_hash: &str,
    ext: &str,
) -> Result<PathBuf, FoldclipError> {
    let (clean_ext, hash8) = validate_clip_extension_and_hash8(full_hash, ext)?;
    let (year, month, day, time_str) = utc_date_parts_and_time(created_at_ms)?;
    let file_name = format!("{year:04}{month:02}{day:02}T{time_str}Z_{hash8}.{clean_ext}");
    Ok(Path::new(PINNED_DIR_NAME).join(file_name))
}

fn validate_clip_extension_and_hash8<'a>(
    full_hash: &'a str,
    ext: &'a str,
) -> Result<(&'a str, &'a str), FoldclipError> {
    let clean_ext = ext.trim_start_matches('.');
    if clean_ext.is_empty() || !clean_ext.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return Err(FoldclipError::InvalidPath(format!(
            "clip extension must be non-empty ASCII alphanumeric: {ext:?}"
        )));
    }

    let hash8 = hash_prefix8(full_hash);
    if !is_valid_hash8(hash8) {
        return Err(FoldclipError::InvalidPath(format!(
            "clip hash must start with {HASH_PREFIX_LEN} lowercase hex characters"
        )));
    }

    Ok((clean_ext, hash8))
}

/// Parses a relative path matching `history/YYYY-MM-DD/<HHMMSSmmm>_<hash8>.<ext>`.
pub fn parse_history_relative_path(rel_path: &Path) -> Option<ParsedHistoryFilename> {
    let mut parts = Vec::with_capacity(3);
    for component in rel_path.components() {
        match component {
            Component::Normal(segment) => parts.push(segment.to_str()?),
            _ => return None,
        }
    }
    if parts.len() != 3 || parts[0] != HISTORY_DIR_NAME {
        return None;
    }

    let (year, month, day) = parse_iso_date(parts[1])?;
    let days = days_from_civil(year, month, day)?;

    let (stem, extension) = parts[2].rsplit_once('.')?;
    if extension.is_empty() {
        return None;
    }
    let (time_str, hash8) = stem.split_once('_')?;
    if !is_valid_hash8(hash8) {
        return None;
    }
    let ms_of_day = parse_hhmmssmmm(time_str)?;
    let created_at_ms = days.checked_mul(MS_PER_DAY)?.checked_add(ms_of_day)?;

    Some(ParsedHistoryFilename {
        created_at_ms,
        hash8: hash8.to_owned(),
        extension: extension.to_owned(),
    })
}

/// Parses a standard pinned clip filename matching `<YYYYMMDDTHHMMSSmmmZ>_<hash8>.<ext>`.
pub fn parse_pinned_filename(file_name: &str) -> Option<ParsedPinnedFilename> {
    let (stem, extension) = file_name.rsplit_once('.')?;
    if extension.is_empty() {
        return None;
    }
    let (ts_str, hash8) = stem.split_once('_')?;
    if !is_valid_hash8(hash8) {
        return None;
    }
    let bytes = ts_str.as_bytes();
    if !ts_str.is_ascii() || bytes.len() != 19 || bytes[8] != b'T' || bytes[18] != b'Z' {
        return None;
    }

    let year = parse_ascii_digits(&ts_str[0..4])?;
    let month = u32::try_from(parse_ascii_digits(&ts_str[4..6])?).ok()?;
    let day = u32::try_from(parse_ascii_digits(&ts_str[6..8])?).ok()?;
    let days = days_from_civil(year, month, day)?;
    let ms_of_day = parse_hhmmssmmm(&ts_str[9..18])?;
    let created_at_ms = days.checked_mul(MS_PER_DAY)?.checked_add(ms_of_day)?;

    Some(ParsedPinnedFilename {
        created_at_ms,
        hash8: hash8.to_owned(),
        extension: extension.to_owned(),
    })
}

/// Parses a relative path matching `pinned/<YYYYMMDDTHHMMSSmmmZ>_<hash8>.<ext>`.
pub fn parse_pinned_relative_path(rel_path: &Path) -> Option<ParsedPinnedFilename> {
    let mut parts = Vec::with_capacity(2);
    for component in rel_path.components() {
        match component {
            Component::Normal(segment) => parts.push(segment.to_str()?),
            _ => return None,
        }
    }
    if parts.len() != 2 || parts[0] != PINNED_DIR_NAME {
        return None;
    }
    parse_pinned_filename(parts[1])
}

/// Atomically pins a `History Clip` (and its optional `Sidecar`) from `history/` to
/// `pinned/<YYYYMMDDTHHMMSSmmmZ>_<hash8>.<ext>`.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidPath`] if `relative_path` does not point to a valid clip under
/// `history/`, [`FoldclipError::NotFound`] if the source file is missing,
/// [`FoldclipError::AlreadyExists`] if the target path already exists in `pinned/`,
/// [`FoldclipError::PayloadTooLarge`]/[`FoldclipError::InvalidUtf8`]/[`FoldclipError::InvalidImage`]
/// if the clip fails validation, or [`FoldclipError::Io`] if renaming fails.
pub fn pin_clip(
    folder: &SyncFolder,
    config: &SyncConfig,
    relative_path: &Path,
) -> Result<MovedClip, FoldclipError> {
    move_clip_between_zones(
        folder,
        config,
        relative_path,
        ClipZone::History,
        ClipZone::Pinned,
    )
}

/// Atomically unpins a `Pinned Clip` (and its optional `Sidecar`) from `pinned/` back into its
/// corresponding UTC date folder `history/YYYY-MM-DD/<HHMMSSmmm>_<hash8>.<ext>`.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidPath`] if `relative_path` does not point to a valid clip under
/// `pinned/`, [`FoldclipError::NotFound`] if the source file is missing,
/// [`FoldclipError::AlreadyExists`] if the target path already exists in `history/`,
/// [`FoldclipError::PayloadTooLarge`]/[`FoldclipError::InvalidUtf8`]/[`FoldclipError::InvalidImage`]
/// if the clip fails validation, or [`FoldclipError::Io`] if renaming fails.
pub fn unpin_clip(
    folder: &SyncFolder,
    config: &SyncConfig,
    relative_path: &Path,
) -> Result<MovedClip, FoldclipError> {
    move_clip_between_zones(
        folder,
        config,
        relative_path,
        ClipZone::Pinned,
        ClipZone::History,
    )
}

fn move_clip_between_zones(
    folder: &SyncFolder,
    config: &SyncConfig,
    relative_path: &Path,
    expected_src_zone: ClipZone,
    target_zone: ClipZone,
) -> Result<MovedClip, FoldclipError> {
    let (src_zone, normalized_rel) = validate_clip_zone_relative_path(relative_path)?;
    if src_zone != expected_src_zone {
        let expected_dir = match expected_src_zone {
            ClipZone::History => HISTORY_DIR_NAME,
            ClipZone::Pinned => PINNED_DIR_NAME,
        };
        return Err(FoldclipError::InvalidPath(format!(
            "clip path must be under '{expected_dir}/': {}",
            to_posix_relative_path(&normalized_rel)
        )));
    }

    let parsed = inspect_clip_file(folder, config, &normalized_rel)?;
    let ext = normalized_rel
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)
        .ok_or_else(|| {
            FoldclipError::InvalidPath(format!(
                "clip path has no file extension: {}",
                parsed.relative_path
            ))
        })?;

    let dst_rel = match target_zone {
        ClipZone::Pinned => pinned_relative_path(parsed.created_at_ms, &parsed.hash, &ext)?,
        ClipZone::History => history_relative_path(parsed.created_at_ms, &parsed.hash, &ext)?,
    };
    let dst_posix = to_posix_relative_path(&dst_rel);

    let src_abs = folder.root().join(&normalized_rel);
    let dst_abs = folder.root().join(&dst_rel);
    if fs::symlink_metadata(&dst_abs).is_ok() {
        return Err(FoldclipError::AlreadyExists(format!(
            "clip target {dst_posix}"
        )));
    }

    let src_sidecar_abs = sidecar_path_for(&src_abs)
        .ok()
        .filter(|path| fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file()));
    let dst_sidecar_abs = sidecar_path_for(&dst_abs)?;

    let from_sidecar_relative_path = src_sidecar_abs
        .as_deref()
        .and_then(|path| path.strip_prefix(folder.root()).ok())
        .map(to_posix_relative_path);
    let to_sidecar_relative_path = if src_sidecar_abs.is_some() {
        let rel = dst_sidecar_abs.strip_prefix(folder.root()).map_err(|_| {
            FoldclipError::InvalidPath(format!(
                "sidecar path escaped sync folder: {}",
                dst_sidecar_abs.display()
            ))
        })?;
        Some(to_posix_relative_path(rel))
    } else {
        None
    };

    let dst_parent = dst_abs.parent().ok_or_else(|| {
        FoldclipError::InvalidPath(format!(
            "destination clip path has no parent directory: {}",
            dst_abs.display()
        ))
    })?;
    fs::create_dir_all(dst_parent)?;
    if let Err(err) = fs::rename(&src_abs, &dst_abs) {
        cleanup_empty_zone_parents(&dst_abs, folder, target_zone);
        return Err(FoldclipError::Io(err));
    }

    if let Some(src_sc) = &src_sidecar_abs {
        if let Err(err) = fs::rename(src_sc, &dst_sidecar_abs) {
            let _ = fs::rename(&dst_abs, &src_abs);
            cleanup_empty_zone_parents(&dst_abs, folder, target_zone);
            return Err(FoldclipError::Io(err));
        }
    } else if let Err(err) = remove_file_if_exists(&dst_sidecar_abs) {
        let _ = fs::rename(&dst_abs, &src_abs);
        cleanup_empty_zone_parents(&dst_abs, folder, target_zone);
        return Err(err);
    }

    cleanup_empty_zone_parents(&src_abs, folder, expected_src_zone);

    Ok(MovedClip {
        from_relative_path: parsed.relative_path,
        to_relative_path: dst_posix,
        from_sidecar_relative_path,
        to_sidecar_relative_path,
        zone: target_zone,
        kind: parsed.kind,
        hash: parsed.hash,
        created_at_ms: parsed.created_at_ms,
        byte_size: parsed.byte_size,
    })
}

fn cleanup_empty_zone_parents(src_abs: &Path, folder: &SyncFolder, zone: ClipZone) {
    let zone_root = match zone {
        ClipZone::History => folder.history_dir(),
        ClipZone::Pinned => folder.pinned_dir(),
    };
    let mut cursor = src_abs.parent();
    while let Some(dir) = cursor {
        if dir == zone_root || dir == folder.root() {
            break;
        }
        if fs::remove_dir(dir).is_err() {
            break;
        }
        cursor = dir.parent();
    }
}

/// Writes a plain-text `History Clip` as exact UTF-8 bytes without BOM, applying deduplication and
/// optional `Sidecar` persistence.
///
/// # Errors
///
/// Returns [`FoldclipError::PayloadTooLarge`] if `text` exceeds `config.history.max_text_size_mb`,
/// [`FoldclipError::InvalidTimestamp`] if `options.created_at_ms` is invalid,
/// [`FoldclipError::WriteVerificationFailed`] if post-write BLAKE3 verification fails, or
/// [`FoldclipError::Io`] / [`FoldclipError::SidecarSerialize`] on I/O or metadata errors.
pub fn write_text_history_clip(
    folder: &SyncFolder,
    config: &SyncConfig,
    text: &str,
    options: &WriteClipOptions,
) -> Result<ClipWriteOutcome, FoldclipError> {
    let bytes = text.as_bytes();
    check_payload_size(ClipKind::Text, bytes, config.history.max_text_size_mb)?;

    let payload = ClipPayload {
        kind: ClipKind::Text,
        bytes,
        extension: "txt",
        image_width: None,
        image_height: None,
    };
    write_history_clip_inner(folder, payload, options)
}

/// Validates and writes an image `History Clip`, applying deduplication and optional `Sidecar`
/// persistence.
///
/// # Errors
///
/// Returns [`FoldclipError::PayloadTooLarge`] if `bytes` exceeds `config.history.max_image_size_mb`,
/// [`FoldclipError::InvalidImage`] if `bytes` fails magic header or dimension checks,
/// [`FoldclipError::InvalidTimestamp`] if `options.created_at_ms` is invalid,
/// [`FoldclipError::WriteVerificationFailed`] if post-write BLAKE3 verification fails, or
/// [`FoldclipError::Io`] / [`FoldclipError::SidecarSerialize`] on I/O or metadata errors.
pub fn write_image_history_clip(
    folder: &SyncFolder,
    config: &SyncConfig,
    bytes: &[u8],
    options: &WriteClipOptions,
) -> Result<ClipWriteOutcome, FoldclipError> {
    check_payload_size(ClipKind::Image, bytes, config.history.max_image_size_mb)?;

    let image_meta = inspect_image(bytes)?;
    let payload = ClipPayload {
        kind: ClipKind::Image,
        bytes,
        extension: image_meta.format.extension(),
        image_width: Some(image_meta.width),
        image_height: Some(image_meta.height),
    };
    write_history_clip_inner(folder, payload, options)
}

fn check_payload_size(kind: ClipKind, bytes: &[u8], max_mb: u32) -> Result<(), FoldclipError> {
    let max_bytes = u64::from(max_mb).saturating_mul(BYTES_PER_MIB);
    let byte_size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if byte_size > max_bytes {
        return Err(FoldclipError::PayloadTooLarge {
            kind,
            byte_size,
            max_bytes,
        });
    }
    Ok(())
}

fn write_history_clip_inner(
    folder: &SyncFolder,
    payload: ClipPayload<'_>,
    options: &WriteClipOptions,
) -> Result<ClipWriteOutcome, FoldclipError> {
    let created_at_ms = match options.created_at_ms {
        Some(ts) => ts,
        None => current_utc_millis()?,
    };
    let full_hash = blake3_hex(payload.bytes);
    let hash8 = hash_prefix8(&full_hash);
    let new_rel_path = history_relative_path(created_at_ms, &full_hash, payload.extension)?;

    if let Some(pinned_rel) = find_matching_pinned_clip(folder, payload.bytes.len(), &full_hash)? {
        return Ok(ClipWriteOutcome::SkippedPinned {
            existing_relative_path: pinned_rel,
            hash: full_hash,
        });
    }

    let duplicate_olds =
        find_matching_history_clips(folder, payload.bytes.len(), hash8, &full_hash)?;

    let new_abs_path = folder.root().join(&new_rel_path);
    let existed_before = new_abs_path.exists();
    atomic_write(&new_abs_path, payload.bytes)?;

    let actual_hash = blake3_file_hex(&new_abs_path)?;
    if actual_hash != full_hash {
        if !existed_before {
            let _ = remove_file_if_exists(&new_abs_path);
        }
        return Err(FoldclipError::WriteVerificationFailed {
            path: new_abs_path,
            expected_hash: full_hash,
            actual_hash,
        });
    }

    let sidecar_relative_path = match &options.sidecar {
        SidecarOption::Disabled => None,
        SidecarOption::Enabled(origin) if origin.is_empty() => None,
        SidecarOption::Enabled(origin) => {
            let sidecar_meta = SidecarMetadata {
                schema: SidecarMetadata::CURRENT_SCHEMA,
                created_at_ms,
                source_app: non_empty_trimmed(origin.source_app.as_deref()),
                source_app_name: non_empty_trimmed(origin.source_app_name.as_deref()),
                device: non_empty_trimmed(origin.device.as_deref()),
            };
            let sidecar_abs = match write_sidecar(&new_abs_path, &sidecar_meta) {
                Ok(path) => path,
                Err(err) => {
                    if !existed_before {
                        let _ = remove_file_if_exists(&new_abs_path);
                    }
                    return Err(err);
                }
            };
            let sidecar_rel = sidecar_abs.strip_prefix(folder.root()).map_err(|_| {
                FoldclipError::InvalidPath(format!(
                    "sidecar path escaped sync folder: {}",
                    sidecar_abs.display()
                ))
            })?;
            Some(to_posix_relative_path(sidecar_rel))
        }
    };

    if sidecar_relative_path.is_none() {
        if let Ok(stale_sidecar) = sidecar_path_for(&new_abs_path) {
            remove_file_if_exists(&stale_sidecar)?;
        }
    }

    let new_parent = new_abs_path.parent();
    let mut replaced_paths = Vec::new();
    for (old_rel, old_abs) in duplicate_olds {
        if old_abs == new_abs_path {
            continue;
        }
        remove_file_if_exists(&old_abs)?;
        if let Ok(old_sidecar) = sidecar_path_for(&old_abs) {
            remove_file_if_exists(&old_sidecar)?;
        }
        if let Some(old_parent) = old_abs
            .parent()
            .filter(|parent| Some(*parent) != new_parent)
        {
            // Only succeeds when the old UTC date directory has become empty.
            let _ = fs::remove_dir(old_parent);
        }
        replaced_paths.push(to_posix_relative_path(&old_rel));
    }

    let byte_size = u64::try_from(payload.bytes.len()).unwrap_or(u64::MAX);
    Ok(ClipWriteOutcome::Written(WrittenClip {
        relative_path: to_posix_relative_path(&new_rel_path),
        sidecar_relative_path,
        kind: payload.kind,
        hash: full_hash,
        created_at_ms,
        byte_size,
        image_width: payload.image_width,
        image_height: payload.image_height,
        replaced_paths,
    }))
}

fn find_matching_pinned_clip(
    folder: &SyncFolder,
    expected_len: usize,
    full_hash: &str,
) -> Result<Option<String>, FoldclipError> {
    let pinned_dir = folder.pinned_dir();
    if !pinned_dir.is_dir() {
        return Ok(None);
    }

    let expected_u64 = u64::try_from(expected_len).unwrap_or(u64::MAX);
    let mut entries: Vec<_> = fs::read_dir(&pinned_dir)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());

    for entry in entries {
        let rel_path = Path::new(PINNED_DIR_NAME).join(entry.file_name());
        if is_ignorable_sync_entry(&rel_path) || !entry.file_type()?.is_file() {
            continue;
        }

        let Some(ext) = rel_path.extension().and_then(|ext| ext.to_str()) else {
            continue;
        };
        if !is_supported_text_extension(ext) && !is_supported_image_extension(ext) {
            continue;
        }

        if entry.metadata()?.len() != expected_u64 {
            continue;
        }

        if blake3_file_hex(&entry.path())? == full_hash {
            return Ok(Some(to_posix_relative_path(&rel_path)));
        }
    }

    Ok(None)
}

fn find_matching_history_clips(
    folder: &SyncFolder,
    expected_len: usize,
    hash8: &str,
    full_hash: &str,
) -> Result<Vec<(PathBuf, PathBuf)>, FoldclipError> {
    let history_dir = folder.history_dir();
    if !history_dir.is_dir() {
        return Ok(Vec::new());
    }

    let expected_u64 = u64::try_from(expected_len).unwrap_or(u64::MAX);
    let mut date_dirs: Vec<_> = fs::read_dir(&history_dir)?.collect::<Result<Vec<_>, _>>()?;
    date_dirs.sort_by_key(|entry| entry.file_name());

    let mut matches = Vec::new();
    for date_entry in date_dirs {
        let rel_dir = Path::new(HISTORY_DIR_NAME).join(date_entry.file_name());
        if should_ignore_path(&rel_dir) || !date_entry.file_type()?.is_dir() {
            continue;
        }

        let mut files: Vec<_> = fs::read_dir(date_entry.path())?.collect::<Result<Vec<_>, _>>()?;
        files.sort_by_key(|entry| entry.file_name());

        for file_entry in files {
            let rel_file = rel_dir.join(file_entry.file_name());
            if is_ignorable_sync_entry(&rel_file) || !file_entry.file_type()?.is_file() {
                continue;
            }

            let Some(parsed) = parse_history_relative_path(&rel_file) else {
                continue;
            };
            if parsed.hash8 != hash8
                || (!is_supported_text_extension(&parsed.extension)
                    && !is_supported_image_extension(&parsed.extension))
            {
                continue;
            }
            if file_entry.metadata()?.len() != expected_u64 {
                continue;
            }

            if blake3_file_hex(&file_entry.path())? == full_hash {
                matches.push((rel_file, file_entry.path()));
            }
        }
    }

    Ok(matches)
}

pub(crate) fn is_ignorable_sync_entry(rel_path: &Path) -> bool {
    should_ignore_path(rel_path) || is_sidecar_path(rel_path) || is_syncthing_conflict(rel_path)
}

pub(crate) fn blake3_file_hex(path: &Path) -> Result<String, FoldclipError> {
    let mut file = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = [0u8; HASH_READ_BUFFER_SIZE];
    loop {
        let read_bytes = file.read(&mut buf)?;
        if read_bytes == 0 {
            break;
        }
        hasher.update(&buf[..read_bytes]);
    }
    Ok(hasher.finalize().to_hex().to_string())
}

pub(crate) fn remove_file_if_exists(path: &Path) -> Result<(), FoldclipError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(FoldclipError::Io(err)),
    }
}

pub(crate) fn to_posix_relative_path(rel_path: &Path) -> String {
    let mut segments = Vec::new();
    for component in rel_path.components() {
        if let Component::Normal(segment) = component {
            segments.push(segment.to_string_lossy().into_owned());
        }
    }
    segments.join("/")
}

pub(crate) fn current_utc_millis() -> Result<i64, FoldclipError> {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| FoldclipError::InvalidTimestamp(-1))?;
    i64::try_from(elapsed.as_millis()).map_err(|_| FoldclipError::InvalidTimestamp(i64::MAX))
}

fn is_valid_hash8(hash8: &str) -> bool {
    hash8.len() == HASH_PREFIX_LEN
        && hash8
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn parse_iso_date(date: &str) -> Option<(i64, u32, u32)> {
    let bytes = date.as_bytes();
    if !date.is_ascii() || bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year = parse_ascii_digits(&date[0..4])?;
    let month = u32::try_from(parse_ascii_digits(&date[5..7])?).ok()?;
    let day = u32::try_from(parse_ascii_digits(&date[8..10])?).ok()?;
    if !(MIN_YEAR..=MAX_YEAR).contains(&year) {
        return None;
    }
    Some((year, month, day))
}

fn parse_hhmmssmmm(time: &str) -> Option<i64> {
    if !time.is_ascii() || time.len() != 9 {
        return None;
    }
    let hour = parse_ascii_digits(&time[0..2])?;
    let minute = parse_ascii_digits(&time[2..4])?;
    let second = parse_ascii_digits(&time[4..6])?;
    let millis = parse_ascii_digits(&time[6..9])?;

    if hour > 23 || minute > 59 || second > 59 || millis > 999 {
        return None;
    }

    Some(((hour * 3_600 + minute * 60 + second) * 1_000) + millis)
}

fn parse_ascii_digits(text: &str) -> Option<i64> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse::<i64>().ok()
}

// Howard Hinnant's civil-from-days algorithm (days since 1970-01-01 UTC).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(month <= 2);

    let month_u32 = u32::try_from(month).unwrap_or(1);
    let day_u32 = u32::try_from(day).unwrap_or(1);
    (year, month_u32, day_u32)
}

fn days_from_civil(year: i64, month: u32, day: u32) -> Option<i64> {
    if !(MIN_YEAR..=MAX_YEAR).contains(&year) || !(1..=12).contains(&month) {
        return None;
    }
    if day < 1 || day > days_in_month(year, month) {
        return None;
    }

    let y = year - i64::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            let is_leap = (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0);
            if is_leap {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidecar::read_sidecar;
    use tempfile::TempDir;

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

    #[test]
    fn utc_formatting_and_path_parsing_roundtrip() {
        // 2026-12-15T01:53:01.842Z from docs/storage-protocol.md
        let ts = 1_797_299_581_842;
        let (date, time) = format_utc_date_and_time(ts).expect("format utc");
        assert_eq!(date, "2026-12-15");
        assert_eq!(time, "015301842");

        let hash = blake3_hex(b"hello");
        let rel = history_relative_path(ts, &hash, "txt").expect("build history path");
        assert_eq!(
            to_posix_relative_path(&rel),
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

        assert!(parse_history_relative_path(Path::new(
            "history/2026-02-29/000000000_a1b2c3d4.txt"
        ))
        .is_none());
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
            to_posix_relative_path(&rel),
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
            parse_pinned_relative_path(Path::new("history/20261215T015301842Z_a1b2c3d4.txt"))
                .is_none()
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
        let moved_meta = read_sidecar(&folder.root().join(&expected_pinned_sidecar))
            .expect("read pinned sidecar");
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
}
