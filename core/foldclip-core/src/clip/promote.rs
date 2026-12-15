use std::path::Path;

use super::naming::{
    current_utc_millis, history_relative_path, parse_history_relative_path, to_posix_relative_path,
};
use super::payload::locate_clip_file;
use super::pin::{
    lowercase_clip_extension, move_clip_with_sidecar, MoveClipRequest, SidecarMovePolicy,
};
use super::{PromoteClipOutcome, PromoteSkipReason};
use crate::clip_scan::inspect_clip_file;
use crate::config::SyncConfig;
use crate::error::FoldclipError;
use crate::model::ClipZone;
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
/// if the destination path already exists; [`FoldclipError::InvalidTimestamp`] if the system
/// clock timestamp cannot be represented; [`FoldclipError::PayloadTooLarge`] /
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
/// Returns the same errors as [`promote_history_clip`], validating `target_created_at_ms` is
/// non-negative and within years `1970..=9999`.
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
    let ext = lowercase_clip_extension(&file.normalized_relative, &parsed.relative_path)?;

    let dst_rel = history_relative_path(target_created_at_ms, &parsed.hash, &ext)?;
    let dst_posix = to_posix_relative_path(&dst_rel);
    if dst_posix.eq_ignore_ascii_case(&parsed.relative_path) {
        return Ok(PromoteClipOutcome::Skipped {
            relative_path: parsed.relative_path,
            reason: PromoteSkipReason::AlreadyCurrent,
        });
    }

    let moved = move_clip_with_sidecar(
        folder,
        MoveClipRequest {
            parsed,
            src_rel: &file.normalized_relative,
            dst_rel: &dst_rel,
            src_zone: ClipZone::History,
            dst_zone: ClipZone::History,
            created_at_ms: target_created_at_ms,
            sidecar_policy: SidecarMovePolicy::UpdateCreatedAtMs(target_created_at_ms),
        },
    )?;

    Ok(PromoteClipOutcome::Promoted(moved))
}
