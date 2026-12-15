use std::fs;
use std::path::Path;

use super::naming::{
    current_utc_millis, history_relative_path, parse_history_relative_path, remove_file_if_exists,
    to_posix_relative_path,
};
use super::payload::locate_clip_file;
use super::pin::cleanup_empty_zone_parents;
use super::{MovedClip, PromoteClipOutcome, PromoteSkipReason};
use crate::clip_scan::inspect_clip_file;
use crate::config::SyncConfig;
use crate::error::FoldclipError;
use crate::model::ClipZone;
use crate::sidecar::{read_sidecar, sidecar_path_for, write_sidecar};
use crate::sync_folder::SyncFolder;

/// Promotes an older standard `History Clip` to the current UTC timestamp path
/// `history/<today>/<now>_<hash8>.<ext>`, updating its `Sidecar` `created_at_ms` when present.
///
/// `Pinned Clip` entries and manually placed non-standard files are left untouched and return
/// [`PromoteClipOutcome::Skipped`].
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidPath`] if `relative_path` escapes `history/` or `pinned/`,
/// is ignored/`Sidecar`/conflict, uses an unsupported extension, or is not a regular file;
/// [`FoldclipError::NotFound`] if the source file is missing; [`FoldclipError::AlreadyExists`]
/// if the destination path already exists; [`FoldclipError::PayloadTooLarge`] /
/// [`FoldclipError::InvalidUtf8`] / [`FoldclipError::InvalidImage`] if validation fails; or
/// [`FoldclipError::Io`] / [`FoldclipError::SidecarSerialize`] on disk errors.
pub fn promote_history_clip(
    folder: &SyncFolder,
    config: &SyncConfig,
    relative_path: &Path,
) -> Result<PromoteClipOutcome, FoldclipError> {
    promote_history_clip_at(folder, config, relative_path, current_utc_millis()?)
}

/// Promotes an older standard `History Clip` to an explicit UTC timestamp `target_created_at_ms`.
///
/// See [`promote_history_clip`] for skip and error semantics.
///
/// # Errors
///
/// Returns the same errors as [`promote_history_clip`], plus [`FoldclipError::InvalidTimestamp`]
/// when `target_created_at_ms` is negative or outside years `1970..=9999`.
pub fn promote_history_clip_at(
    folder: &SyncFolder,
    config: &SyncConfig,
    relative_path: &Path,
    target_created_at_ms: i64,
) -> Result<PromoteClipOutcome, FoldclipError> {
    let file = locate_clip_file(folder, relative_path)?;
    if file.zone == ClipZone::Pinned {
        return Ok(PromoteClipOutcome::Skipped {
            relative_path: file.posix_relative,
            reason: PromoteSkipReason::Pinned,
        });
    }

    if parse_history_relative_path(&file.normalized_relative).is_none() {
        return Ok(PromoteClipOutcome::Skipped {
            relative_path: file.posix_relative,
            reason: PromoteSkipReason::NonStandardFilename,
        });
    }

    let parsed = inspect_clip_file(folder, config, &file.normalized_relative)?;
    let ext = file
        .extension()
        .map(str::to_ascii_lowercase)
        .ok_or_else(|| {
            FoldclipError::InvalidPath(format!(
                "clip path has no file extension: {}",
                parsed.relative_path
            ))
        })?;

    let dst_rel = history_relative_path(target_created_at_ms, &parsed.hash, &ext)?;
    let dst_posix = to_posix_relative_path(&dst_rel);
    if dst_posix == parsed.relative_path {
        return Ok(PromoteClipOutcome::Skipped {
            relative_path: parsed.relative_path,
            reason: PromoteSkipReason::AlreadyCurrent,
        });
    }

    let src_abs = folder.root().join(&file.normalized_relative);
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

    let updated_sidecar = match src_sidecar_abs.as_deref() {
        Some(src_sc) => match read_sidecar(src_sc) {
            Ok(mut meta) => {
                meta.created_at_ms = target_created_at_ms;
                Some(meta)
            }
            // Preserve unparseable sidecars verbatim rather than silently dropping user/sync files.
            Err(FoldclipError::SidecarParse(_)) => None,
            Err(err) => return Err(err),
        },
        None => None,
    };

    let dst_parent = dst_abs.parent().ok_or_else(|| {
        FoldclipError::InvalidPath(format!(
            "destination clip path has no parent directory: {}",
            dst_abs.display()
        ))
    })?;
    fs::create_dir_all(dst_parent)?;
    if let Err(err) = fs::rename(&src_abs, &dst_abs) {
        cleanup_empty_zone_parents(&dst_abs, folder, ClipZone::History);
        return Err(FoldclipError::Io(err));
    }

    match (src_sidecar_abs.as_deref(), updated_sidecar) {
        (Some(src_sc), Some(meta)) => {
            if let Err(err) = write_sidecar(&dst_abs, &meta) {
                let _ = fs::rename(&dst_abs, &src_abs);
                cleanup_empty_zone_parents(&dst_abs, folder, ClipZone::History);
                return Err(err);
            }
            if src_sc != dst_sidecar_abs {
                if let Err(err) = remove_file_if_exists(src_sc) {
                    let _ = remove_file_if_exists(&dst_sidecar_abs);
                    let _ = fs::rename(&dst_abs, &src_abs);
                    cleanup_empty_zone_parents(&dst_abs, folder, ClipZone::History);
                    return Err(err);
                }
            }
        }
        (Some(src_sc), None) => {
            if let Err(err) = fs::rename(src_sc, &dst_sidecar_abs) {
                let _ = fs::rename(&dst_abs, &src_abs);
                cleanup_empty_zone_parents(&dst_abs, folder, ClipZone::History);
                return Err(FoldclipError::Io(err));
            }
        }
        (None, _) => {
            if let Err(err) = remove_file_if_exists(&dst_sidecar_abs) {
                let _ = fs::rename(&dst_abs, &src_abs);
                cleanup_empty_zone_parents(&dst_abs, folder, ClipZone::History);
                return Err(err);
            }
        }
    }

    cleanup_empty_zone_parents(&src_abs, folder, ClipZone::History);

    Ok(PromoteClipOutcome::Promoted(MovedClip {
        from_relative_path: parsed.relative_path,
        to_relative_path: dst_posix,
        from_sidecar_relative_path,
        to_sidecar_relative_path,
        zone: ClipZone::History,
        kind: parsed.kind,
        hash: parsed.hash,
        created_at_ms: target_created_at_ms,
        byte_size: parsed.byte_size,
    }))
}
