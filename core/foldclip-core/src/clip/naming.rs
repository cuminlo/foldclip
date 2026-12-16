use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::{ParsedHistoryFilename, ParsedPinnedFilename, HASH_PREFIX_LEN, HASH_READ_BUFFER_SIZE};
use crate::error::FoldclipError;
use crate::sidecar::is_sidecar_path;
use crate::sync_folder::{
    is_syncthing_conflict, should_ignore_path, HISTORY_DIR_NAME, PINNED_DIR_NAME,
};

const MS_PER_DAY: i64 = 86_400_000;
const MIN_YEAR: i64 = 1970;
const MAX_YEAR: i64 = 9999;

const TEXT_EXTENSIONS: &[&str] = &["txt", "md", "json", "yaml", "yml", "toml", "csv", "log"];
const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "gif"];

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

/// Returns `true` if `ext` (without leading dot) is any supported text or image clip extension.
pub(crate) fn is_supported_clip_extension(ext: &str) -> bool {
    is_supported_text_extension(ext) || is_supported_image_extension(ext)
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

    #[test]
    fn to_posix_relative_path_normalizes_normal_components() {
        let rel = Path::new("history")
            .join("2026-12-15")
            .join("015301842_a1b2c3d4.txt");
        assert_eq!(
            to_posix_relative_path(&rel),
            "history/2026-12-15/015301842_a1b2c3d4.txt"
        );
    }
}
