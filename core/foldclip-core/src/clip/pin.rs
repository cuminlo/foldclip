use std::fs;
use std::path::Path;

use super::naming::{
    history_relative_path, pinned_relative_path, remove_file_if_exists, to_posix_relative_path,
};
use super::MovedClip;
use crate::clip_scan::{inspect_clip_file, validate_clip_zone_relative_path};
use crate::config::SyncConfig;
use crate::error::FoldclipError;
use crate::model::ClipZone;
use crate::sidecar::sidecar_path_for;
use crate::sync_folder::{SyncFolder, HISTORY_DIR_NAME, PINNED_DIR_NAME};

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

pub(super) fn cleanup_empty_zone_parents(src_abs: &Path, folder: &SyncFolder, zone: ClipZone) {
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
