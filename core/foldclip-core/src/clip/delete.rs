use std::fs;
use std::path::Path;

use super::naming::remove_file_if_exists;
use super::payload::locate_clip_file;
use super::pin::cleanup_empty_zone_parents;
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
    let file = locate_clip_file(folder, relative_path)?;
    fs::remove_file(&file.absolute_path)?;
    let sidecar_abs = sidecar_path_for(&file.absolute_path)?;
    remove_file_if_exists(&sidecar_abs)?;
    cleanup_empty_zone_parents(&file.absolute_path, folder, file.zone);
    Ok(())
}
