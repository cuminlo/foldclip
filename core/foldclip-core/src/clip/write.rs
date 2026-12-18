use std::fs;
use std::path::{Path, PathBuf};

use super::naming::{
    blake3_file_hex, blake3_hex, current_utc_millis, hash_prefix8, history_relative_path,
    is_ignorable_sync_entry, is_supported_image_extension, is_supported_text_extension,
    parse_history_relative_path, remove_file_if_exists, to_posix_relative_path,
};
use super::{
    non_empty_trimmed, ClipPayload, ClipWriteOutcome, SidecarOption, WriteClipOptions, WrittenClip,
    BYTES_PER_MIB,
};
use crate::config::SyncConfig;
use crate::error::FoldclipError;
use crate::image_meta::inspect_image;
use crate::model::{ClipKind, SidecarMetadata};
use crate::sidecar::{sidecar_path_for, write_sidecar};
use crate::sync_folder::{
    atomic_write, should_ignore_path, SyncFolder, HISTORY_DIR_NAME, PINNED_DIR_NAME,
};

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

pub(crate) fn check_payload_size(
    kind: ClipKind,
    bytes: &[u8],
    max_mb: u32,
) -> Result<(), FoldclipError> {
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

pub(crate) fn write_verified_clip_bytes(
    folder: &SyncFolder,
    rel_path: &Path,
    bytes: &[u8],
    full_hash: &str,
    created_at_ms: i64,
    sidecar: &SidecarOption,
) -> Result<Option<String>, FoldclipError> {
    let abs_path = folder.root().join(rel_path);
    let existed_before = abs_path.exists();
    atomic_write(&abs_path, bytes)?;

    let actual_hash = blake3_file_hex(&abs_path)?;
    if actual_hash != full_hash {
        if !existed_before {
            let _ = remove_file_if_exists(&abs_path);
        }
        return Err(FoldclipError::WriteVerificationFailed {
            path: PathBuf::from(to_posix_relative_path(rel_path)),
            expected_hash: full_hash.to_owned(),
            actual_hash,
        });
    }

    let sidecar_relative_path = match sidecar {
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
            let sidecar_abs = match write_sidecar(&abs_path, &sidecar_meta) {
                Ok(path) => path,
                Err(err) => {
                    if !existed_before {
                        let _ = remove_file_if_exists(&abs_path);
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
        if let Ok(stale_sidecar) = sidecar_path_for(&abs_path) {
            remove_file_if_exists(&stale_sidecar)?;
        }
    }

    Ok(sidecar_relative_path)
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

    let sidecar_relative_path = write_verified_clip_bytes(
        folder,
        &new_rel_path,
        payload.bytes,
        &full_hash,
        created_at_ms,
        &options.sidecar,
    )?;

    let new_abs_path = folder.root().join(&new_rel_path);
    let new_rel_posix_lower = to_posix_relative_path(&new_rel_path).to_lowercase();

    let new_parent = new_abs_path.parent();
    let mut replaced_paths = Vec::new();
    for (old_rel, old_abs) in duplicate_olds {
        if old_abs == new_abs_path
            || to_posix_relative_path(&old_rel).to_lowercase() == new_rel_posix_lower
        {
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
    // Depth-first walk in deterministic (sorted) order: manually pinned files may
    // live in subdirectories, mirroring the recursive clip scan, so a duplicate of
    // `pinned/sub/x.txt` must be detected just like a top-level pinned file.
    let mut stack: Vec<(PathBuf, PathBuf)> = vec![(pinned_dir, PathBuf::from(PINNED_DIR_NAME))];
    while let Some((dir, rel_dir)) = stack.pop() {
        let mut entries: Vec<_> = fs::read_dir(&dir)?.collect::<Result<Vec<_>, _>>()?;
        entries.sort_by_key(|entry| entry.file_name());

        let mut subdirs: Vec<(PathBuf, PathBuf)> = Vec::new();
        for entry in entries {
            let rel_path = rel_dir.join(entry.file_name());
            if is_ignorable_sync_entry(&rel_path) {
                continue;
            }
            let file_type = entry.file_type()?;
            if file_type.is_dir() {
                subdirs.push((entry.path(), rel_path));
                continue;
            }
            if !file_type.is_file() {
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
        // Push reversed so the first (sorted) subdirectory is visited first.
        stack.extend(subdirs.into_iter().rev());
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
