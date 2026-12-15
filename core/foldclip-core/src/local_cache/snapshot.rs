use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;

use crate::clip::{
    is_supported_image_extension, is_supported_text_extension, to_posix_relative_path,
};
use crate::error::FoldclipError;
use crate::sidecar::is_sidecar_path;
use crate::snippet::{
    is_folder_meta_conflict, is_supported_snippet_extension, FOLDER_META_FILE_NAME,
};
use crate::sync_folder::{
    is_syncthing_conflict, should_ignore_path, SyncFolder, HISTORY_DIR_NAME, PINNED_DIR_NAME,
    SNIPPETS_DIR_NAME,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EntryKind {
    Clip,
    Sidecar,
    Snippet,
    GroupMeta,
}

impl EntryKind {
    pub(super) fn as_db_str(self) -> &'static str {
        match self {
            Self::Clip => "clip",
            Self::Sidecar => "sidecar",
            Self::Snippet => "snippet",
            Self::GroupMeta => "group_meta",
        }
    }

    pub(super) fn from_db_str(raw: &str) -> rusqlite::Result<Self> {
        match raw {
            "clip" => Ok(Self::Clip),
            "sidecar" => Ok(Self::Sidecar),
            "snippet" => Ok(Self::Snippet),
            "group_meta" => Ok(Self::GroupMeta),
            other => Err(rusqlite::Error::FromSqlConversionFailure(
                1,
                rusqlite::types::Type::Text,
                format!("unknown tracked entry kind '{other}'").into(),
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct FileStat {
    pub(super) byte_size: u64,
    pub(super) mtime_sec: i64,
    pub(super) mtime_nanos: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TrackedEntry {
    pub(super) entry_kind: EntryKind,
    pub(super) stat: FileStat,
}

#[derive(Debug, Default)]
pub(super) struct DiskSnapshot {
    pub(super) clips: HashMap<String, FileStat>,
    pub(super) sidecars: HashMap<String, FileStat>,
    pub(super) snippets: HashMap<String, FileStat>,
    pub(super) group_metas: HashMap<String, FileStat>,
}

pub(super) fn scan_disk_snapshot(folder: &SyncFolder) -> Result<DiskSnapshot, FoldclipError> {
    let mut snapshot = DiskSnapshot::default();

    let history_dir = folder.history_dir();
    if history_dir.exists() {
        scan_clip_zone_stats(&history_dir, Path::new(HISTORY_DIR_NAME), &mut snapshot)?;
    }

    let pinned_dir = folder.pinned_dir();
    if pinned_dir.exists() {
        scan_clip_zone_stats(&pinned_dir, Path::new(PINNED_DIR_NAME), &mut snapshot)?;
    }

    let snippets_dir = folder.snippets_dir();
    if snippets_dir.exists() {
        scan_snippet_stats(&snippets_dir, Path::new(SNIPPETS_DIR_NAME), &mut snapshot)?;
    }

    Ok(snapshot)
}

fn scan_clip_zone_stats(
    dir_abs: &Path,
    dir_rel: &Path,
    snapshot: &mut DiskSnapshot,
) -> Result<(), FoldclipError> {
    for entry_res in fs::read_dir(dir_abs)? {
        let entry = entry_res?;
        let rel_path = dir_rel.join(entry.file_name());
        if should_ignore_path(&rel_path) {
            continue;
        }

        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            scan_clip_zone_stats(&entry.path(), &rel_path, snapshot)?;
            continue;
        }
        if !file_type.is_file() || is_syncthing_conflict(&rel_path) {
            continue;
        }

        if is_sidecar_path(&rel_path) {
            let meta = entry.metadata()?;
            snapshot
                .sidecars
                .insert(to_posix_relative_path(&rel_path), metadata_to_stat(&meta));
            continue;
        }

        let Some(ext) = rel_path.extension().and_then(|ext| ext.to_str()) else {
            continue;
        };
        if !is_supported_text_extension(ext) && !is_supported_image_extension(ext) {
            continue;
        }

        let meta = entry.metadata()?;
        snapshot
            .clips
            .insert(to_posix_relative_path(&rel_path), metadata_to_stat(&meta));
    }
    Ok(())
}

fn scan_snippet_stats(
    dir_abs: &Path,
    dir_rel: &Path,
    snapshot: &mut DiskSnapshot,
) -> Result<(), FoldclipError> {
    let is_snippets_root = dir_rel == Path::new(SNIPPETS_DIR_NAME);
    for entry_res in fs::read_dir(dir_abs)? {
        let entry = entry_res?;
        let file_name = entry.file_name();
        let rel_path = dir_rel.join(&file_name);
        if should_ignore_path(&rel_path) {
            continue;
        }

        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            scan_snippet_stats(&entry.path(), &rel_path, snapshot)?;
            continue;
        }
        if !file_type.is_file() {
            continue;
        }

        if !is_snippets_root
            && (file_name == FOLDER_META_FILE_NAME
                || file_name.to_str().is_some_and(is_folder_meta_conflict))
        {
            let meta = entry.metadata()?;
            snapshot
                .group_metas
                .insert(to_posix_relative_path(&rel_path), metadata_to_stat(&meta));
            continue;
        }

        let Some(ext) = rel_path.extension().and_then(|ext| ext.to_str()) else {
            continue;
        };
        if !is_supported_snippet_extension(ext) {
            continue;
        }

        let meta = entry.metadata()?;
        snapshot
            .snippets
            .insert(to_posix_relative_path(&rel_path), metadata_to_stat(&meta));
    }
    Ok(())
}

fn metadata_to_stat(meta: &fs::Metadata) -> FileStat {
    let (mtime_sec, mtime_nanos) = match meta.modified() {
        Ok(modified) => match modified.duration_since(UNIX_EPOCH) {
            Ok(dur) => (
                i64::try_from(dur.as_secs()).unwrap_or(i64::MAX),
                i64::from(dur.subsec_nanos()),
            ),
            Err(err) => {
                let dur = err.duration();
                let secs = i64::try_from(dur.as_secs()).unwrap_or(i64::MAX);
                (-secs, i64::from(dur.subsec_nanos()))
            }
        },
        Err(_) => (0, 0),
    };
    FileStat {
        byte_size: meta.len(),
        mtime_sec,
        mtime_nanos,
    }
}
