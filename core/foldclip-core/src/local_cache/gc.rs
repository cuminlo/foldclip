//! `History Clip` garbage collection, orphan `Sidecar` cleanup, and empty date directory
//! reclamation.
//!
//! Cleanup is strictly confined to `history/`; `pinned/` and `snippets/` are never touched.

use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use super::schema::sqlite_err;
use super::store::{delete_clip_row, sync_tracked_files};
use super::LocalCache;
use crate::clip::{
    current_utc_millis, is_supported_image_extension, is_supported_text_extension,
    parse_history_relative_path, to_posix_relative_path,
};
use crate::clip_scan::{scan_zone_clips, ParsedClip};
use crate::config::SyncConfig;
use crate::error::FoldclipError;
use crate::model::ClipZone;
use crate::sidecar::{is_sidecar_path, sidecar_path_for, sidecar_stem};
use crate::sync_folder::{is_syncthing_conflict, should_ignore_path, SyncFolder, HISTORY_DIR_NAME};

const MS_PER_DAY: i128 = 86_400_000;

/// Summary counters produced by [`LocalCache::run_gc`] and [`LocalCache::run_gc_at`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GcReport {
    /// Number of expired or over-limit `History Clip` files removed.
    pub clips_removed: usize,
    /// Number of paired or orphaned `Sidecar` files removed.
    pub sidecars_removed: usize,
    /// Number of cached thumbnail files removed from the `Local Cache`.
    pub thumbnails_removed: usize,
    /// Number of emptied `history/YYYY-MM-DD/` directories removed.
    pub empty_date_dirs_removed: usize,
}

impl LocalCache {
    /// Runs `History Clip` garbage collection using the current UTC time.
    ///
    /// Strictly confined to `history/`: retains the newest `max_items` entries (0 unlimited),
    /// removes entries older than `max_age_days` (0 unlimited), deletes each removed clip's
    /// source file, paired `Sidecar`, `Local Cache` row, and cached thumbnail, cleans orphaned
    /// history `Sidecar` files, and reclaims empty `history/YYYY-MM-DD/` directories.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidConfig`] if the configuration is invalid,
    /// [`FoldclipError::Io`] on filesystem failures, or [`FoldclipError::LocalCache`] on SQLite
    /// failures.
    pub fn run_gc(
        &mut self,
        folder: &SyncFolder,
        config: &SyncConfig,
    ) -> Result<GcReport, FoldclipError> {
        self.run_gc_at(folder, config, current_utc_millis()?)
    }

    /// Runs `History Clip` garbage collection at an explicit UTC timestamp in milliseconds.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidConfig`] if the configuration is invalid,
    /// [`FoldclipError::Io`] on filesystem failures, or [`FoldclipError::LocalCache`] on SQLite
    /// failures.
    pub fn run_gc_at(
        &mut self,
        folder: &SyncFolder,
        config: &SyncConfig,
        now_ms: i64,
    ) -> Result<GcReport, FoldclipError> {
        config.validate()?;
        let clips_to_remove = select_history_clips_to_remove(folder, config, now_ms)?;
        let mut report = GcReport::default();
        let mut removed_tracked_paths: Vec<String> = Vec::new();

        for clip in &clips_to_remove {
            let clip_abs = folder.root().join(&clip.relative_path);
            if remove_file_if_present(&clip_abs)? {
                report.clips_removed += 1;
            }
            removed_tracked_paths.push(clip.relative_path.clone());

            if let Ok(sidecar_rel) = sidecar_path_for(Path::new(&clip.relative_path)) {
                let sidecar_rel_str = to_posix_relative_path(&sidecar_rel);
                if remove_file_if_present(&folder.root().join(&sidecar_rel))? {
                    report.sidecars_removed += 1;
                }
                removed_tracked_paths.push(sidecar_rel_str);
            }
        }

        for orphan_rel in collect_orphan_history_sidecars(folder)? {
            if remove_file_if_present(&folder.root().join(&orphan_rel))? {
                report.sidecars_removed += 1;
            }
            removed_tracked_paths.push(orphan_rel);
        }

        report.empty_date_dirs_removed = remove_empty_history_date_dirs(folder)?;

        let tracked = self.load_tracked_entries()?;
        let mut next_tracked = tracked.clone();
        for relative_path in &removed_tracked_paths {
            next_tracked.remove(relative_path);
        }

        let tx = self.conn.transaction().map_err(sqlite_err)?;
        for clip in &clips_to_remove {
            let _ = delete_clip_row(&tx, &clip.relative_path)?;
        }
        sync_tracked_files(&tx, &tracked, &next_tracked)?;
        tx.commit().map_err(sqlite_err)?;

        for clip in &clips_to_remove {
            if !self.has_image_clip_with_hash(&clip.hash)? {
                report.thumbnails_removed += self.remove_thumbnails_for(clip)?;
            }
        }
        report.thumbnails_removed += self.sweep_orphan_thumbnails()?;

        Ok(report)
    }

    fn remove_thumbnails_for(&self, clip: &ParsedClip) -> Result<usize, FoldclipError> {
        let thumbnail_dir = self.cache_dir.join(super::THUMBNAILS_DIR_NAME);
        if !thumbnail_dir.is_dir() {
            return Ok(0);
        }

        let mut stems = vec![clip.hash.clone()];
        if let Some(stem) = Path::new(&clip.relative_path)
            .file_stem()
            .and_then(|stem| stem.to_str())
        {
            if stem != clip.hash {
                stems.push(stem.to_owned());
            }
        }

        let mut removed = 0;
        for stem in stems {
            let thumbnail = thumbnail_dir.join(format!("{stem}.webp"));
            if remove_file_if_present(&thumbnail)? {
                removed += 1;
            }
        }
        Ok(removed)
    }
}

fn select_history_clips_to_remove(
    folder: &SyncFolder,
    config: &SyncConfig,
    now_ms: i64,
) -> Result<Vec<ParsedClip>, FoldclipError> {
    let scan = scan_zone_clips(folder, config, ClipZone::History)?;
    let max_items = usize::try_from(config.history.max_items).unwrap_or(usize::MAX);
    let max_age_days = config.history.max_age_days;
    let cutoff_ms = i128::from(now_ms) - i128::from(max_age_days) * MS_PER_DAY;

    let mut removals = Vec::new();
    for (index, clip) in scan
        .clips
        .into_iter()
        .filter(|clip| clip.is_standard_filename)
        .enumerate()
    {
        let exceeds_max_items = max_items != 0 && index >= max_items;
        let older_than_max_age = max_age_days != 0 && i128::from(clip.created_at_ms) < cutoff_ms;
        if exceeds_max_items || older_than_max_age {
            removals.push(clip);
        }
    }
    Ok(removals)
}

fn remove_file_if_present(path: &Path) -> Result<bool, FoldclipError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
        Err(err) => Err(FoldclipError::Io(err)),
    }
}

fn collect_orphan_history_sidecars(folder: &SyncFolder) -> Result<Vec<String>, FoldclipError> {
    let history_dir = folder.history_dir();
    if !history_dir.exists() {
        return Ok(Vec::new());
    }
    let mut orphans = Vec::new();
    for entry in fs::read_dir(&history_dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !is_utc_date_dir_name(&name) {
            continue;
        }
        let dir_rel = Path::new(HISTORY_DIR_NAME).join(&name);
        collect_orphan_sidecars_in_date_dir(&entry.path(), &dir_rel, &mut orphans)?;
    }
    orphans.sort();
    Ok(orphans)
}

fn collect_orphan_sidecars_in_date_dir(
    dir_abs: &Path,
    dir_rel: &Path,
    orphans: &mut Vec<String>,
) -> Result<(), FoldclipError> {
    let mut entries: Vec<_> = fs::read_dir(dir_abs)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());

    let mut clip_stems: HashSet<String> = HashSet::new();
    let mut sidecar_names: Vec<String> = Vec::new();

    for entry in entries {
        let rel_path = dir_rel.join(entry.file_name());
        if should_ignore_path(&rel_path) {
            continue;
        }
        let file_type = entry.file_type()?;
        if !file_type.is_file() || is_syncthing_conflict(&rel_path) {
            continue;
        }
        let Ok(file_name) = entry.file_name().into_string() else {
            continue;
        };
        if is_sidecar_path(Path::new(&file_name)) {
            sidecar_names.push(file_name);
        } else if is_standard_history_clip_file_name(dir_rel, &file_name) {
            if let Some(stem) = Path::new(&file_name)
                .file_stem()
                .and_then(|stem| stem.to_str())
            {
                clip_stems.insert(stem.to_owned());
            }
        }
    }

    for sidecar_name in sidecar_names {
        let Some(stem) = sidecar_stem(&sidecar_name) else {
            continue;
        };
        if !is_standard_history_clip_stem(dir_rel, stem) {
            continue;
        }
        if !clip_stems.contains(stem) {
            let rel_path = dir_rel.join(&sidecar_name);
            orphans.push(to_posix_relative_path(&rel_path));
        }
    }
    Ok(())
}

fn is_standard_history_clip_file_name(dir_rel: &Path, file_name: &str) -> bool {
    Path::new(file_name)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            is_supported_text_extension(extension) || is_supported_image_extension(extension)
        })
        && parse_history_relative_path(&dir_rel.join(file_name)).is_some()
}

fn is_standard_history_clip_stem(dir_rel: &Path, stem: &str) -> bool {
    parse_history_relative_path(&dir_rel.join(format!("{stem}.txt"))).is_some()
}

fn remove_empty_history_date_dirs(folder: &SyncFolder) -> Result<usize, FoldclipError> {
    let history_dir = folder.history_dir();
    if !history_dir.exists() {
        return Ok(0);
    }

    let mut date_dirs: Vec<PathBuf> = Vec::new();
    for entry_result in fs::read_dir(&history_dir)? {
        let entry = entry_result?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if is_utc_date_dir_name(&name) {
            date_dirs.push(entry.path());
        }
    }
    date_dirs.sort();

    let mut removed = 0;
    for date_dir in date_dirs {
        let mut entries = fs::read_dir(&date_dir)?;
        if entries.next().transpose()?.is_none() {
            match fs::remove_dir(&date_dir) {
                Ok(()) => removed += 1,
                Err(err) if err.kind() == ErrorKind::NotFound => {}
                Err(err) => return Err(FoldclipError::Io(err)),
            }
        }
    }
    Ok(removed)
}

fn is_utc_date_dir_name(name: &str) -> bool {
    let synthetic = Path::new(HISTORY_DIR_NAME)
        .join(name)
        .join("000000000_00000000.txt");
    parse_history_relative_path(&synthetic).is_some()
}
