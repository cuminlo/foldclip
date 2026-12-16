//! On-demand payload loading from `Sync Folder` for text and image clips.

use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

use super::naming::{
    is_supported_clip_extension, is_supported_image_extension, is_supported_text_extension,
    to_posix_relative_path,
};
use super::BYTES_PER_MIB;
use crate::clip_scan::{matches_image_extension, validate_clip_zone_relative_path};
use crate::config::SyncConfig;
use crate::error::FoldclipError;
use crate::image_meta::inspect_image;
use crate::model::{ClipKind, ClipZone};
use crate::sync_folder::SyncFolder;

pub(super) struct LocatedClipFile {
    pub(super) zone: ClipZone,
    pub(super) normalized_relative: PathBuf,
    pub(super) posix_relative: String,
    pub(super) absolute_path: PathBuf,
    pub(super) byte_size: u64,
}

impl LocatedClipFile {
    pub(super) fn extension(&self) -> Option<&str> {
        self.normalized_relative
            .extension()
            .and_then(|ext| ext.to_str())
    }
}

pub(super) fn locate_clip_file(
    folder: &SyncFolder,
    relative_path: &Path,
) -> Result<LocatedClipFile, FoldclipError> {
    let (zone, normalized_relative) = validate_clip_zone_relative_path(relative_path)?;
    let posix_relative = to_posix_relative_path(&normalized_relative);
    let ext = normalized_relative
        .extension()
        .and_then(|ext| ext.to_str())
        .ok_or_else(|| {
            FoldclipError::InvalidPath(format!("clip path has no file extension: {posix_relative}"))
        })?;
    if !is_supported_clip_extension(ext) {
        return Err(FoldclipError::InvalidPath(format!(
            "unsupported clip extension '.{ext}': {posix_relative}"
        )));
    }

    let absolute_path = folder.root().join(&normalized_relative);
    let metadata = match fs::symlink_metadata(&absolute_path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            return Err(FoldclipError::NotFound(format!(
                "clip file {posix_relative}"
            )));
        }
        Err(err) => return Err(FoldclipError::Io(err)),
    };
    if !metadata.is_file() {
        return Err(FoldclipError::InvalidPath(format!(
            "clip path is not a regular file: {posix_relative}"
        )));
    }

    Ok(LocatedClipFile {
        zone,
        normalized_relative,
        posix_relative,
        absolute_path,
        byte_size: metadata.len(),
    })
}

fn read_clip_bytes(
    file: &LocatedClipFile,
    config: &SyncConfig,
    kind: ClipKind,
) -> Result<Vec<u8>, FoldclipError> {
    let ext = file.extension().unwrap_or_default();
    let supported = match kind {
        ClipKind::Text => is_supported_text_extension(ext),
        ClipKind::Image => is_supported_image_extension(ext),
        ClipKind::File => false,
    };
    if !supported {
        let label = match kind {
            ClipKind::Text => "text",
            ClipKind::Image => "image",
            ClipKind::File => "file",
        };
        return Err(FoldclipError::InvalidPath(format!(
            "clip is not a supported {label} file: {}",
            file.posix_relative
        )));
    }

    let max_mb = match kind {
        ClipKind::Text => config.history.max_text_size_mb,
        ClipKind::Image => config.history.max_image_size_mb,
        ClipKind::File => 0,
    };
    let max_bytes = u64::from(max_mb).saturating_mul(BYTES_PER_MIB);
    let byte_size = file.byte_size;
    if byte_size > max_bytes {
        return Err(FoldclipError::PayloadTooLarge {
            kind,
            byte_size,
            max_bytes,
        });
    }

    let capacity = usize::try_from(byte_size).unwrap_or(0);
    let handle = File::open(&file.absolute_path)?;
    let mut bytes = Vec::with_capacity(capacity);
    handle
        .take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > max_bytes {
        return Err(FoldclipError::PayloadTooLarge {
            kind,
            byte_size: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
            max_bytes,
        });
    }
    Ok(bytes)
}

/// Lazily loads the full UTF-8 text payload of a `Clip` directly from `Sync Folder` on demand,
/// enforcing `config.history.max_text_size_mb` to respect the memory budget.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidPath`] if `relative_path` is not a valid `history/` or
/// `pinned/` text path, [`FoldclipError::NotFound`] if the file does not exist,
/// [`FoldclipError::PayloadTooLarge`] if the file exceeds `max_text_size_mb`,
/// [`FoldclipError::InvalidUtf8`] if the file contains invalid UTF-8, or [`FoldclipError::Io`]
/// on filesystem read errors.
pub fn load_clip_text(
    folder: &SyncFolder,
    config: &SyncConfig,
    relative_path: &str,
) -> Result<String, FoldclipError> {
    let file = locate_clip_file(folder, Path::new(relative_path))?;
    let bytes = read_clip_bytes(&file, config, ClipKind::Text)?;
    String::from_utf8(bytes).map_err(|err| FoldclipError::InvalidUtf8 {
        path: PathBuf::from(&file.posix_relative),
        source: std::io::Error::new(ErrorKind::InvalidData, err.utf8_error()),
    })
}

/// Lazily loads the full image payload of a `Clip` directly from `Sync Folder` on demand,
/// enforcing `config.history.max_image_size_mb` to respect the memory budget.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidPath`] if `relative_path` is not a valid `history/` or
/// `pinned/` image path, [`FoldclipError::NotFound`] if the file does not exist,
/// [`FoldclipError::PayloadTooLarge`] if the file exceeds `max_image_size_mb`,
/// [`FoldclipError::InvalidImage`] if the bytes fail image header validation or do not match
/// the file extension, or [`FoldclipError::Io`] on filesystem read errors.
pub fn load_clip_image(
    folder: &SyncFolder,
    config: &SyncConfig,
    relative_path: &str,
) -> Result<Vec<u8>, FoldclipError> {
    let file = locate_clip_file(folder, Path::new(relative_path))?;
    let bytes = read_clip_bytes(&file, config, ClipKind::Image)?;
    let ext = file.extension().unwrap_or_default();
    let metadata = inspect_image(&bytes)?;
    if !matches_image_extension(ext, metadata.format) {
        return Err(FoldclipError::InvalidImage(format!(
            "file extension '.{ext}' does not match detected {:?} image header",
            metadata.format
        )));
    }
    Ok(bytes)
}
