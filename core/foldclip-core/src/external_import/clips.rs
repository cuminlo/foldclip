use std::collections::HashSet;
use std::path::PathBuf;

use super::{ExternalImportClip, ExternalImportClipPayload, ExternalImportExecution};
use crate::clip::{
    blake3_hex, check_payload_size, current_utc_millis, history_relative_path,
    pinned_relative_path, to_posix_relative_path, write_verified_clip_bytes,
};
use crate::clip_scan::scan_clips;
use crate::config::SyncConfig;
use crate::error::FoldclipError;
use crate::image_meta::inspect_image;
use crate::model::{ClipKind, ClipZone};
use crate::sync_folder::SyncFolder;

struct ZoneHashIndex {
    history: HashSet<String>,
    pinned: HashSet<String>,
}

impl ZoneHashIndex {
    fn from_folder(folder: &SyncFolder, config: &SyncConfig) -> Result<Self, FoldclipError> {
        let mut history = HashSet::new();
        let mut pinned = HashSet::new();
        for clip in scan_clips(folder, config)?.clips {
            match clip.zone {
                ClipZone::History => {
                    history.insert(clip.hash);
                }
                ClipZone::Pinned => {
                    pinned.insert(clip.hash);
                }
            }
        }
        Ok(Self { history, pinned })
    }

    fn contains_for_zone(&self, zone: ClipZone, hash: &str) -> bool {
        match zone {
            ClipZone::History => self.pinned.contains(hash) || self.history.contains(hash),
            ClipZone::Pinned => self.pinned.contains(hash),
        }
    }

    fn record(&mut self, zone: ClipZone, hash: String) {
        match zone {
            ClipZone::History => {
                self.history.insert(hash);
            }
            ClipZone::Pinned => {
                self.pinned.insert(hash);
            }
        }
    }
}

pub(super) fn import_clips(
    folder: &SyncFolder,
    config: &SyncConfig,
    clips: &[ExternalImportClip],
    execution: &mut ExternalImportExecution,
) -> Result<(), FoldclipError> {
    if clips.is_empty() {
        return Ok(());
    }

    let mut existing = ZoneHashIndex::from_folder(folder, config)?;
    for clip in clips {
        import_single_clip(folder, config, clip, &mut existing, execution)?;
    }
    Ok(())
}

fn import_single_clip(
    folder: &SyncFolder,
    config: &SyncConfig,
    clip: &ExternalImportClip,
    existing: &mut ZoneHashIndex,
    execution: &mut ExternalImportExecution,
) -> Result<(), FoldclipError> {
    let Some((bytes, ext)) = validate_clip_payload(config, &clip.payload) else {
        execution.report.clips_skipped += 1;
        return Ok(());
    };

    let full_hash = blake3_hex(bytes);
    if existing.contains_for_zone(clip.zone, &full_hash) {
        execution.report.clips_deduplicated += 1;
        return Ok(());
    }

    let created_at_ms = match clip.created_at_ms {
        Some(ts) => ts,
        None => current_utc_millis()?,
    };
    let rel_path = match build_zone_relative_path(clip.zone, created_at_ms, &full_hash, ext) {
        Ok(path) => path,
        Err(FoldclipError::InvalidTimestamp(_)) => {
            execution.report.clips_skipped += 1;
            return Ok(());
        }
        Err(err) => return Err(err),
    };

    let sidecar_rel = write_verified_clip_bytes(
        folder,
        &rel_path,
        bytes,
        &full_hash,
        created_at_ms,
        &clip.sidecar,
    )?;

    execution
        .written_relative_paths
        .push(to_posix_relative_path(&rel_path));
    if let Some(sidecar) = sidecar_rel {
        execution.written_relative_paths.push(sidecar);
    }

    existing.record(clip.zone, full_hash);
    match clip.zone {
        ClipZone::History => execution.report.history_clips_imported += 1,
        ClipZone::Pinned => execution.report.pinned_clips_imported += 1,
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
            check_payload_size(ClipKind::Text, bytes, config.history.max_text_size_mb).ok()?;
            Some((bytes, "txt"))
        }
        ExternalImportClipPayload::Image(bytes) => {
            check_payload_size(ClipKind::Image, bytes, config.history.max_image_size_mb).ok()?;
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
