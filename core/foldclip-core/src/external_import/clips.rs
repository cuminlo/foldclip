use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::{ExternalImportClip, ExternalImportClipPayload, ExternalImportReport};
use crate::clip::{
    blake3_file_hex, blake3_hex, current_utc_millis, history_relative_path, non_empty_trimmed,
    pinned_relative_path, remove_file_if_exists, to_posix_relative_path, SidecarOption,
    BYTES_PER_MIB,
};
use crate::clip_scan::scan_clips;
use crate::config::SyncConfig;
use crate::error::FoldclipError;
use crate::image_meta::inspect_image;
use crate::model::{ClipZone, SidecarMetadata};
use crate::sidecar::{sidecar_path_for, write_sidecar};
use crate::sync_folder::{atomic_write, SyncFolder};

pub(super) fn import_clips(
    folder: &SyncFolder,
    config: &SyncConfig,
    clips: &[ExternalImportClip],
    report: &mut ExternalImportReport,
    written_relative_paths: &mut Vec<String>,
) -> Result<(), FoldclipError> {
    if clips.is_empty() {
        return Ok(());
    }

    let mut existing_hashes: HashSet<String> = scan_clips(folder, config)?
        .clips
        .into_iter()
        .map(|clip| clip.hash)
        .collect();

    for clip in clips {
        import_single_clip(
            folder,
            config,
            clip,
            &mut existing_hashes,
            report,
            written_relative_paths,
        )?;
    }

    Ok(())
}

fn import_single_clip(
    folder: &SyncFolder,
    config: &SyncConfig,
    clip: &ExternalImportClip,
    existing_hashes: &mut HashSet<String>,
    report: &mut ExternalImportReport,
    written_relative_paths: &mut Vec<String>,
) -> Result<(), FoldclipError> {
    let Some((bytes, ext)) = validate_clip_payload(config, &clip.payload) else {
        report.clips_skipped += 1;
        return Ok(());
    };

    let full_hash = blake3_hex(bytes);
    if existing_hashes.contains(&full_hash) {
        report.clips_deduplicated += 1;
        return Ok(());
    }

    let created_at_ms = match clip.created_at_ms {
        Some(ts) => ts,
        None => current_utc_millis()?,
    };
    let rel_path = match build_zone_relative_path(clip.zone, created_at_ms, &full_hash, ext) {
        Ok(path) => path,
        Err(FoldclipError::InvalidTimestamp(_)) => {
            report.clips_skipped += 1;
            return Ok(());
        }
        Err(err) => return Err(err),
    };

    let rel_posix = to_posix_relative_path(&rel_path);
    let abs_path = folder.root().join(&rel_path);
    let existed_before = abs_path.exists();

    atomic_write(&abs_path, bytes)?;
    let actual_hash = blake3_file_hex(&abs_path)?;
    if actual_hash != full_hash {
        if !existed_before {
            let _ = remove_file_if_exists(&abs_path);
        }
        return Err(FoldclipError::WriteVerificationFailed {
            path: PathBuf::from(&rel_posix),
            expected_hash: full_hash,
            actual_hash,
        });
    }

    let sidecar_rel = match persist_clip_sidecar(folder, &abs_path, created_at_ms, &clip.sidecar) {
        Ok(rel) => rel,
        Err(err) => {
            if !existed_before {
                let _ = remove_file_if_exists(&abs_path);
            }
            return Err(err);
        }
    };

    written_relative_paths.push(rel_posix);
    if let Some(sidecar) = sidecar_rel {
        written_relative_paths.push(sidecar);
    }

    existing_hashes.insert(full_hash);
    match clip.zone {
        ClipZone::History => report.history_clips_imported += 1,
        ClipZone::Pinned => report.pinned_clips_imported += 1,
    }
    Ok(())
}

fn validate_clip_payload<'a>(
    config: &SyncConfig,
    payload: &'a ExternalImportClipPayload,
) -> Option<(&'a [u8], &'static str)> {
    match payload {
        ExternalImportClipPayload::Text(text) => {
            let bytes = text.as_bytes();
            let max_bytes =
                u64::from(config.history.max_text_size_mb).saturating_mul(BYTES_PER_MIB);
            let byte_size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
            if byte_size > max_bytes {
                return None;
            }
            Some((bytes, "txt"))
        }
        ExternalImportClipPayload::Image(bytes) => {
            let max_bytes =
                u64::from(config.history.max_image_size_mb).saturating_mul(BYTES_PER_MIB);
            let byte_size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
            if byte_size > max_bytes {
                return None;
            }
            let image_meta = inspect_image(bytes).ok()?;
            Some((bytes, image_meta.format.extension()))
        }
    }
}

fn build_zone_relative_path(
    zone: ClipZone,
    created_at_ms: i64,
    full_hash: &str,
    ext: &str,
) -> Result<PathBuf, FoldclipError> {
    match zone {
        ClipZone::History => history_relative_path(created_at_ms, full_hash, ext),
        ClipZone::Pinned => pinned_relative_path(created_at_ms, full_hash, ext),
    }
}

fn persist_clip_sidecar(
    folder: &SyncFolder,
    clip_abs: &Path,
    created_at_ms: i64,
    sidecar: &SidecarOption,
) -> Result<Option<String>, FoldclipError> {
    match sidecar {
        SidecarOption::Enabled(origin) if !origin.is_empty() => {
            let meta = SidecarMetadata {
                schema: SidecarMetadata::CURRENT_SCHEMA,
                created_at_ms,
                source_app: non_empty_trimmed(origin.source_app.as_deref()),
                source_app_name: non_empty_trimmed(origin.source_app_name.as_deref()),
                device: non_empty_trimmed(origin.device.as_deref()),
            };
            let sidecar_abs = write_sidecar(clip_abs, &meta)?;
            let sidecar_rel = sidecar_abs.strip_prefix(folder.root()).map_err(|_| {
                FoldclipError::InvalidPath(format!(
                    "sidecar path escaped sync folder: {}",
                    sidecar_abs.display()
                ))
            })?;
            Ok(Some(to_posix_relative_path(sidecar_rel)))
        }
        SidecarOption::Disabled | SidecarOption::Enabled(_) => {
            if let Ok(stale_sidecar) = sidecar_path_for(clip_abs) {
                remove_file_if_exists(&stale_sidecar)?;
            }
            Ok(None)
        }
    }
}
