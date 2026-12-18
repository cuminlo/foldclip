//! Bulk clearing of `History Clip` files, paired/orphaned `Sidecar` files, Syncthing conflict
//! copies, empty date directories, `Local Cache` rows, and unreferenced thumbnails.
//!
//! Strictly confined to `history/`; `pinned/` and `snippets/` are never touched.

use std::cmp::Reverse;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use super::remove_file_if_present;
use super::schema::sqlite_err;
use super::store::delete_clip_row;
use super::LocalCache;
use crate::clip::{is_supported_clip_extension, to_posix_relative_path};
use crate::error::FoldclipError;
use crate::self_write_guard::SelfWriteGuard;
use crate::sidecar::is_sidecar_path;
use crate::sync_folder::{is_syncthing_conflict, should_ignore_path, SyncFolder, HISTORY_DIR_NAME};

/// Summary counters produced by [`LocalCache::clear_history`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ClearHistoryReport {
    /// Number of `History Clip` files removed from `history/`.
    pub clips_removed: usize,
    /// Number of paired or orphaned `Sidecar` files removed from `history/`.
    pub sidecars_removed: usize,
    /// Number of Syncthing conflict copies (`*.sync-conflict-*`) removed from `history/`.
    pub conflict_copies_removed: usize,
    /// Number of cached thumbnails removed from `Local Cache`.
    pub thumbnails_removed: usize,
    /// Number of emptied `history/` subdirectories removed.
    pub empty_date_dirs_removed: usize,
}

#[derive(Default)]
struct HistoryRemovalPlan {
    clips: Vec<(PathBuf, String)>,
    sidecars: Vec<(PathBuf, String)>,
    conflicts: Vec<(PathBuf, String)>,
    subdirs: Vec<(PathBuf, PathBuf)>,
}

impl LocalCache {
    /// Removes all `History Clip` files (both standard and manually placed), `Sidecar` files, and
    /// Syncthing conflict copies beneath `history/`, reclaims emptied subdirectories while
    /// preserving `history/`, clears all `history` rows from `Local Cache`, and prunes unreferenced
    /// cached thumbnails.
    ///
    /// `pinned/`, `snippets/`, `config.toml`, `.gitignore`, `.stignore`, and ignored dotfiles are
    /// never touched.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::Io`] on filesystem removal failures or
    /// [`FoldclipError::LocalCache`] on SQLite failures.
    pub fn clear_history(
        &mut self,
        folder: &SyncFolder,
    ) -> Result<ClearHistoryReport, FoldclipError> {
        let (report, _) = self.clear_history_with_guard(folder, None)?;
        Ok(report)
    }

    pub(crate) fn clear_history_with_guard(
        &mut self,
        folder: &SyncFolder,
        guard: Option<&SelfWriteGuard>,
    ) -> Result<(ClearHistoryReport, usize), FoldclipError> {
        let mut report = ClearHistoryReport::default();
        let mut deleted_paths: Vec<String> = Vec::new();

        let history_dir = folder.history_dir();
        if history_dir.is_dir() {
            let mut plan = HistoryRemovalPlan::default();
            collect_history_removals(&history_dir, Path::new(HISTORY_DIR_NAME), &mut plan)?;

            for (abs_path, rel_posix) in plan.clips {
                if remove_file_if_present(&abs_path)? {
                    report.clips_removed += 1;
                    deleted_paths.push(rel_posix);
                }
            }

            for (abs_path, rel_posix) in plan.sidecars {
                if remove_file_if_present(&abs_path)? {
                    report.sidecars_removed += 1;
                    deleted_paths.push(rel_posix);
                }
            }

            for (abs_path, rel_posix) in plan.conflicts {
                if remove_file_if_present(&abs_path)? {
                    report.conflict_copies_removed += 1;
                    deleted_paths.push(rel_posix);
                }
            }

            plan.subdirs.sort_by_key(|(_, rel)| {
                (
                    Reverse(rel.components().count()),
                    to_posix_relative_path(rel),
                )
            });
            for (dir_abs, dir_rel) in plan.subdirs {
                if dir_abs == history_dir {
                    continue;
                }
                if remove_dir_if_empty(&dir_abs)? {
                    report.empty_date_dirs_removed += 1;
                    deleted_paths.push(to_posix_relative_path(&dir_rel));
                }
            }
        }

        let (db_rows_removed, local_rows_removed) = self.clear_history_rows()?;
        report.clips_removed += local_rows_removed;
        if let Some(guard) = guard {
            for rel_posix in &deleted_paths {
                guard.record_deletion(rel_posix);
            }
        }
        report.thumbnails_removed = self.sweep_orphan_thumbnails()?;

        Ok((report, db_rows_removed))
    }

    fn clear_history_rows(&mut self) -> Result<(usize, usize), FoldclipError> {
        let tx = self.conn.transaction().map_err(sqlite_err)?;
        let history_entries = {
            let mut stmt = tx
                .prepare("SELECT relative_path, is_local_only FROM clips WHERE zone = 'history'")
                .map_err(sqlite_err)?;
            let rows = stmt
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? != 0))
                })
                .map_err(sqlite_err)?;
            let mut entries = Vec::new();
            for row in rows {
                entries.push(row.map_err(sqlite_err)?);
            }
            entries
        };

        let mut removed = 0;
        let mut local_removed = 0;
        for (rel_path, is_local_only) in &history_entries {
            if delete_clip_row(&tx, rel_path)?.is_some() {
                removed += 1;
                if *is_local_only {
                    local_removed += 1;
                }
            }
        }

        tx.execute(
            "DELETE FROM tracked_files WHERE substr(relative_path, 1, 8) = 'history/'",
            [],
        )
        .map_err(sqlite_err)?;
        tx.commit().map_err(sqlite_err)?;
        self.bump_mutation_generation();
        Ok((removed, local_removed))
    }
}

fn collect_history_removals(
    dir_abs: &Path,
    dir_rel: &Path,
    plan: &mut HistoryRemovalPlan,
) -> Result<(), FoldclipError> {
    let mut entries: Vec<_> = fs::read_dir(dir_abs)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());

    for entry in entries {
        let rel_path = dir_rel.join(entry.file_name());
        if should_ignore_path(&rel_path) {
            continue;
        }

        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            collect_history_removals(&entry.path(), &rel_path, plan)?;
            plan.subdirs.push((entry.path(), rel_path));
            continue;
        }
        if !file_type.is_file() {
            continue;
        }
        if is_syncthing_conflict(&rel_path) {
            plan.conflicts
                .push((entry.path(), to_posix_relative_path(&rel_path)));
            continue;
        }

        if is_sidecar_path(&rel_path) {
            plan.sidecars
                .push((entry.path(), to_posix_relative_path(&rel_path)));
            continue;
        }

        let Some(ext) = rel_path.extension().and_then(|ext| ext.to_str()) else {
            continue;
        };
        if is_supported_clip_extension(ext) {
            plan.clips
                .push((entry.path(), to_posix_relative_path(&rel_path)));
        }
    }
    Ok(())
}

fn remove_dir_if_empty(dir: &Path) -> Result<bool, FoldclipError> {
    let mut entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(FoldclipError::Io(err)),
    };
    if entries.next().transpose()?.is_some() {
        return Ok(false);
    }
    match fs::remove_dir(dir) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
        Err(err) => Err(FoldclipError::Io(err)),
    }
}
