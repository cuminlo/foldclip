//! `History Clip` garbage collection, orphan `Sidecar` cleanup, and empty date directory
//! reclamation.
//!
//! Cleanup is strictly confined to `history/`; `pinned/` and `snippets/` are never touched.

use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use super::remove_file_if_present;
use super::schema::sqlite_err;
use super::store::{apply_tracked_file_delta, delete_clip_row};
use super::LocalCache;
use crate::clip::{
    current_utc_millis, is_supported_image_extension, is_supported_text_extension,
    parse_history_relative_path, to_posix_relative_path,
};
use crate::config::SyncConfig;
use crate::error::FoldclipError;
use crate::self_write_guard::SelfWriteGuard;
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
    /// Number of Syncthing conflict copies (`*.sync-conflict-*`) removed from `history/`.
    pub conflict_copies_removed: usize,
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
    /// history `Sidecar` files and Syncthing conflict copies, and reclaims empty
    /// `history/YYYY-MM-DD/` directories.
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
        let selection = self.select_gc_candidates(config, now_ms)?;
        let disk = execute_gc_disk_cleanup(folder, &selection.synced_paths)?;
        self.apply_gc_cache_updates(&selection, &disk)
    }

    pub(crate) fn select_gc_candidates(
        &self,
        config: &SyncConfig,
        now_ms: i64,
    ) -> Result<GcSelection, FoldclipError> {
        config.validate()?;
        let max_items = usize::try_from(config.history.max_items).unwrap_or(usize::MAX);
        let max_age_days = config.history.max_age_days;
        if max_items == 0 && max_age_days == 0 {
            return Ok(GcSelection::default());
        }

        let cutoff_ms = i128::from(now_ms) - i128::from(max_age_days) * MS_PER_DAY;
        let mut stmt = self
            .conn
            .prepare(
                "SELECT relative_path, created_at_ms, is_local_only \
                 FROM clips WHERE zone = 'history' \
                 ORDER BY created_at_ms DESC, relative_path ASC",
            )
            .map_err(sqlite_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)? != 0,
                ))
            })
            .map_err(sqlite_err)?;

        let mut selection = GcSelection::default();
        let mut standard_index = 0usize;
        for row in rows {
            let (relative_path, created_at_ms, is_local_only) = row.map_err(sqlite_err)?;
            if !is_local_only && !is_standard_history_clip_relative_path(&relative_path) {
                continue;
            }
            let exceeds_max_items = max_items != 0 && standard_index >= max_items;
            let older_than_max_age = max_age_days != 0 && i128::from(created_at_ms) < cutoff_ms;
            if exceeds_max_items || older_than_max_age {
                if is_local_only {
                    selection.local_file_paths.push(relative_path);
                } else {
                    selection.synced_paths.push(relative_path);
                }
            }
            standard_index += 1;
        }
        Ok(selection)
    }

    pub(crate) fn apply_gc_cache_updates(
        &mut self,
        selection: &GcSelection,
        disk: &GcDiskOutcome,
    ) -> Result<GcReport, FoldclipError> {
        let mut report = GcReport {
            clips_removed: disk.clips_removed,
            sidecars_removed: disk.sidecars_removed,
            conflict_copies_removed: disk.conflict_copies_removed,
            thumbnails_removed: 0,
            empty_date_dirs_removed: disk.empty_date_dirs_removed,
        };

        let tx = self.conn.transaction().map_err(sqlite_err)?;
        for rel in &selection.synced_paths {
            let _ = delete_clip_row(&tx, rel)?;
        }
        for local_rel_path in &selection.local_file_paths {
            if delete_clip_row(&tx, local_rel_path)?.is_some() {
                report.clips_removed += 1;
            }
        }
        apply_tracked_file_delta(&tx, &disk.removed_tracked_paths, &[])?;
        tx.commit().map_err(sqlite_err)?;
        self.bump_mutation_generation();

        report.thumbnails_removed = self.sweep_orphan_thumbnails()?;
        Ok(report)
    }
}

#[derive(Debug, Default)]
pub(crate) struct GcSelection {
    pub(crate) synced_paths: Vec<String>,
    pub(crate) local_file_paths: Vec<String>,
}

#[derive(Debug, Default)]
pub(crate) struct GcDiskOutcome {
    pub(crate) clips_removed: usize,
    pub(crate) sidecars_removed: usize,
    pub(crate) conflict_copies_removed: usize,
    pub(crate) empty_date_dirs_removed: usize,
    pub(crate) removed_tracked_paths: Vec<String>,
    pub(crate) deleted_sync_paths: Vec<String>,
}

pub(crate) fn execute_gc_disk_cleanup(
    folder: &SyncFolder,
    synced_paths: &[String],
) -> Result<GcDiskOutcome, FoldclipError> {
    let mut outcome = GcDiskOutcome::default();

    for clip_rel in synced_paths {
        let clip_abs = folder.root().join(clip_rel);
        if remove_file_if_present(&clip_abs)? {
            outcome.clips_removed += 1;
            outcome.deleted_sync_paths.push(clip_rel.clone());
        }
        outcome.removed_tracked_paths.push(clip_rel.clone());

        if let Ok(sidecar_rel) = sidecar_path_for(Path::new(clip_rel)) {
            let sidecar_rel_str = to_posix_relative_path(&sidecar_rel);
            if remove_file_if_present(&folder.root().join(&sidecar_rel))? {
                outcome.sidecars_removed += 1;
                outcome.deleted_sync_paths.push(sidecar_rel_str.clone());
            }
            outcome.removed_tracked_paths.push(sidecar_rel_str);
        }
    }

    for orphan_rel in collect_orphan_history_sidecars(folder)? {
        if remove_file_if_present(&folder.root().join(&orphan_rel))? {
            outcome.sidecars_removed += 1;
            outcome.deleted_sync_paths.push(orphan_rel.clone());
        }
        outcome.removed_tracked_paths.push(orphan_rel);
    }

    for conflict_rel in collect_history_conflict_copies(folder)? {
        if remove_file_if_present(&folder.root().join(&conflict_rel))? {
            outcome.conflict_copies_removed += 1;
            outcome.deleted_sync_paths.push(conflict_rel);
        }
    }

    let removed_dirs = remove_empty_history_date_dirs(folder)?;
    outcome.empty_date_dirs_removed = removed_dirs.len();
    outcome.deleted_sync_paths.extend(removed_dirs);
    Ok(outcome)
}

/// Runs `History Clip` garbage collection with short cache locks and unlocked filesystem cleanup,
/// registering deleted sync paths in `SelfWriteGuard` after the SQLite transaction commits.
pub(crate) fn run_gc_split(
    cache: &Mutex<LocalCache>,
    folder: &SyncFolder,
    config: &SyncConfig,
    now_ms: i64,
    guard: Option<&SelfWriteGuard>,
) -> Result<GcReport, FoldclipError> {
    config.validate()?;
    let selection = {
        let cache_guard = cache.lock().unwrap_or_else(PoisonError::into_inner);
        cache_guard.select_gc_candidates(config, now_ms)?
    };
    let disk = execute_gc_disk_cleanup(folder, &selection.synced_paths)?;
    let report = {
        let mut cache_guard = cache.lock().unwrap_or_else(PoisonError::into_inner);
        cache_guard.apply_gc_cache_updates(&selection, &disk)?
    };
    if let Some(guard) = guard {
        for rel in &disk.deleted_sync_paths {
            guard.record_deletion(rel);
        }
    }
    Ok(report)
}

fn is_standard_history_clip_relative_path(relative_path: &str) -> bool {
    let Some(parsed) = parse_history_relative_path(Path::new(relative_path)) else {
        return false;
    };
    is_supported_text_extension(&parsed.extension)
        || is_supported_image_extension(&parsed.extension)
}

/// Visits every `history/YYYY-MM-DD/` directory with its absolute path and root-relative path.
fn for_each_history_date_dir(
    folder: &SyncFolder,
    mut visit: impl FnMut(&Path, &Path) -> Result<(), FoldclipError>,
) -> Result<(), FoldclipError> {
    let history_dir = folder.history_dir();
    if !history_dir.exists() {
        return Ok(());
    }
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
        visit(&entry.path(), &dir_rel)?;
    }
    Ok(())
}

fn collect_orphan_history_sidecars(folder: &SyncFolder) -> Result<Vec<String>, FoldclipError> {
    let mut orphans = Vec::new();
    for_each_history_date_dir(folder, |dir_abs, dir_rel| {
        collect_orphan_sidecars_in_date_dir(dir_abs, dir_rel, &mut orphans)
    })?;
    orphans.sort();
    Ok(orphans)
}

/// Syncthing conflict copies (`*.sync-conflict-*`) in `history/` date directories. They are
/// never indexed or shown, so no client can recover them; GC removes them on sight.
fn collect_history_conflict_copies(folder: &SyncFolder) -> Result<Vec<String>, FoldclipError> {
    let mut conflicts = Vec::new();
    for_each_history_date_dir(folder, |dir_abs, dir_rel| {
        for entry in fs::read_dir(dir_abs)? {
            let entry = entry?;
            let rel_path = dir_rel.join(entry.file_name());
            if entry.file_type()?.is_file()
                && is_syncthing_conflict(&rel_path)
                && !should_ignore_path(&rel_path)
            {
                conflicts.push(to_posix_relative_path(&rel_path));
            }
        }
        Ok(())
    })?;
    conflicts.sort();
    Ok(conflicts)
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

fn remove_empty_history_date_dirs(folder: &SyncFolder) -> Result<Vec<String>, FoldclipError> {
    let history_dir = folder.history_dir();
    if !history_dir.exists() {
        return Ok(Vec::new());
    }

    let mut date_dirs = Vec::new();
    for entry_result in fs::read_dir(&history_dir)? {
        let entry = entry_result?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if is_utc_date_dir_name(&name) {
            date_dirs.push((name, entry.path()));
        }
    }
    date_dirs.sort_by(|a, b| a.0.cmp(&b.0));

    let mut removed = Vec::new();
    for (name, date_dir) in date_dirs {
        let mut entries = fs::read_dir(&date_dir)?;
        if entries.next().transpose()?.is_none() {
            match fs::remove_dir(&date_dir) {
                Ok(()) => removed.push(to_posix_relative_path(
                    &Path::new(HISTORY_DIR_NAME).join(&name),
                )),
                Err(err)
                    if matches!(
                        err.kind(),
                        ErrorKind::NotFound | ErrorKind::DirectoryNotEmpty
                    ) => {}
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
