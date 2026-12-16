use std::fs;
use std::path::Path;

use super::naming::{
    history_relative_path, pinned_relative_path, remove_file_if_exists, to_posix_relative_path,
};
use super::MovedClip;
use crate::clip_scan::{inspect_clip_file, validate_clip_zone_relative_path, ParsedClip};
use crate::config::SyncConfig;
use crate::error::FoldclipError;
use crate::model::ClipZone;
use crate::sidecar::{read_sidecar, sidecar_path_for, write_sidecar};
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
    if crate::local_cache::is_local_file_clip_path(&relative_path.to_string_lossy()) {
        return Err(FoldclipError::InvalidInput(
            "local-only file clips cannot be pinned".to_owned(),
        ));
    }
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
    if crate::local_cache::is_local_file_clip_path(&relative_path.to_string_lossy()) {
        return Err(FoldclipError::InvalidInput(
            "local-only file clips cannot be unpinned".to_owned(),
        ));
    }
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
    let ext = lowercase_clip_extension(&normalized_rel, &parsed.relative_path)?;

    let dst_rel = match target_zone {
        ClipZone::Pinned => pinned_relative_path(parsed.created_at_ms, &parsed.hash, &ext)?,
        ClipZone::History => history_relative_path(parsed.created_at_ms, &parsed.hash, &ext)?,
    };
    let created_at_ms = parsed.created_at_ms;
    move_clip_with_sidecar(
        folder,
        MoveClipRequest {
            parsed,
            src_rel: &normalized_rel,
            dst_rel: &dst_rel,
            src_zone: expected_src_zone,
            dst_zone: target_zone,
            created_at_ms,
            sidecar_policy: SidecarMovePolicy::Preserve,
        },
    )
}

pub(super) enum SidecarMovePolicy {
    Preserve,
    UpdateCreatedAtMs(i64),
}

pub(super) struct MoveClipRequest<'a> {
    pub(super) parsed: ParsedClip,
    pub(super) src_rel: &'a Path,
    pub(super) dst_rel: &'a Path,
    pub(super) src_zone: ClipZone,
    pub(super) dst_zone: ClipZone,
    pub(super) created_at_ms: i64,
    pub(super) sidecar_policy: SidecarMovePolicy,
}

pub(super) fn lowercase_clip_extension(
    rel_path: &Path,
    display_path: &str,
) -> Result<String, FoldclipError> {
    rel_path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)
        .ok_or_else(|| {
            FoldclipError::InvalidPath(format!("clip path has no file extension: {display_path}"))
        })
}

pub(super) fn move_clip_with_sidecar(
    folder: &SyncFolder,
    request: MoveClipRequest<'_>,
) -> Result<MovedClip, FoldclipError> {
    let dst_posix = to_posix_relative_path(request.dst_rel);
    let src_abs = folder.root().join(request.src_rel);
    let dst_abs = folder.root().join(request.dst_rel);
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

    let updated_sidecar = match (src_sidecar_abs.as_deref(), request.sidecar_policy) {
        (Some(src_sc), SidecarMovePolicy::UpdateCreatedAtMs(new_ts)) => {
            match read_sidecar(src_sc) {
                Ok(mut meta) => {
                    meta.created_at_ms = new_ts;
                    Some(meta)
                }
                // Preserve unparseable sidecars verbatim rather than silently dropping user/sync files.
                Err(FoldclipError::SidecarParse(_)) => None,
                Err(err) => return Err(err),
            }
        }
        _ => None,
    };

    let dst_parent = dst_abs.parent().ok_or_else(|| {
        FoldclipError::InvalidPath(format!(
            "destination clip path has no parent directory: {}",
            dst_abs.display()
        ))
    })?;
    fs::create_dir_all(dst_parent)?;
    if let Err(err) = fs::rename(&src_abs, &dst_abs) {
        cleanup_empty_zone_parents(&dst_abs, folder, request.dst_zone);
        return Err(FoldclipError::Io(err));
    }

    match (src_sidecar_abs.as_deref(), updated_sidecar) {
        (Some(src_sc), Some(meta)) => {
            if let Err(err) = write_sidecar(&dst_abs, &meta) {
                let _ = fs::rename(&dst_abs, &src_abs);
                cleanup_empty_zone_parents(&dst_abs, folder, request.dst_zone);
                return Err(err);
            }
            if src_sc != dst_sidecar_abs {
                if let Err(err) = remove_file_if_exists(src_sc) {
                    let _ = remove_file_if_exists(&dst_sidecar_abs);
                    let _ = fs::rename(&dst_abs, &src_abs);
                    cleanup_empty_zone_parents(&dst_abs, folder, request.dst_zone);
                    return Err(err);
                }
            }
        }
        (Some(src_sc), None) => {
            if let Err(err) = fs::rename(src_sc, &dst_sidecar_abs) {
                let _ = fs::rename(&dst_abs, &src_abs);
                cleanup_empty_zone_parents(&dst_abs, folder, request.dst_zone);
                return Err(FoldclipError::Io(err));
            }
        }
        (None, _) => {
            if let Err(err) = remove_file_if_exists(&dst_sidecar_abs) {
                let _ = fs::rename(&dst_abs, &src_abs);
                cleanup_empty_zone_parents(&dst_abs, folder, request.dst_zone);
                return Err(err);
            }
        }
    }

    cleanup_empty_zone_parents(&src_abs, folder, request.src_zone);

    Ok(MovedClip {
        from_relative_path: request.parsed.relative_path,
        to_relative_path: dst_posix,
        from_sidecar_relative_path,
        to_sidecar_relative_path,
        zone: request.dst_zone,
        kind: request.parsed.kind,
        hash: request.parsed.hash,
        created_at_ms: request.created_at_ms,
        byte_size: request.parsed.byte_size,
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
