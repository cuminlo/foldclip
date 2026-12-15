use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use super::naming::{
    is_supported_image_extension, is_supported_text_extension, remove_file_if_exists,
    to_posix_relative_path,
};
use super::pin::cleanup_empty_zone_parents;
use crate::clip_scan::validate_clip_zone_relative_path;
use crate::error::FoldclipError;
use crate::sidecar::sidecar_path_for;
use crate::sync_folder::SyncFolder;

/// Deletes a clip (and its optional `Sidecar`) after the user explicitly removes it from the app.
///
/// Directories emptied beneath `history/` are removed while `history/`, `pinned/` and the
/// `Sync Folder` root are preserved.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidPath`] if `relative_path` is not a supported clip under
/// `history/` or `pinned/`, or is not a regular file, [`FoldclipError::NotFound`] if the clip
/// does not exist, or [`FoldclipError::Io`] on filesystem removal errors.
pub fn delete_clip(folder: &SyncFolder, relative_path: &Path) -> Result<(), FoldclipError> {
    let (zone, normalized_rel) = validate_clip_zone_relative_path(relative_path)?;
    let posix_rel = to_posix_relative_path(&normalized_rel);
    let abs_path = folder.root().join(&normalized_rel);

    let ext = normalized_rel
        .extension()
        .and_then(|ext| ext.to_str())
        .ok_or_else(|| {
            FoldclipError::InvalidPath(format!("clip path has no file extension: {posix_rel}"))
        })?;
    if !is_supported_text_extension(ext) && !is_supported_image_extension(ext) {
        return Err(FoldclipError::InvalidPath(format!(
            "unsupported clip extension '.{ext}': {posix_rel}"
        )));
    }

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

    fs::remove_file(&abs_path)?;
    let sidecar_abs = sidecar_path_for(&abs_path)?;
    remove_file_if_exists(&sidecar_abs)?;
    cleanup_empty_zone_parents(&abs_path, folder, zone);
    Ok(())
}
