use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use super::schema::sqlite_err;
use super::snapshot::{scan_disk_snapshot, DiskSnapshot, EntryKind, FileStat, TrackedEntry};
use super::store::{
    apply_snippet_changes, apply_snippet_group_changes, delete_clip_row, replace_all_snippets,
    sync_tracked_files, upsert_clip_row,
};
use super::{
    LocalCache, ReconcileReport, ReconcileWarning, ReconcileWarningKind,
    LARGE_TEXT_INDEX_THRESHOLD_BYTES, MAX_LARGE_TEXT_INDEX_BYTES,
};
use crate::clip::to_posix_relative_path;
use crate::clip_scan::{append_bounded_utf8, inspect_clip_for_index, ClipWarningKind};
use crate::config::SyncConfig;
use crate::error::FoldclipError;
use crate::model::{ClipKind, SnippetSummary};
use crate::sidecar::sidecar_path_for;
use crate::snippet::{
    is_supported_snippet_extension, scan_snippets, SnippetWarningKind, FOLDER_META_FILE_NAME,
    UNCATEGORIZED_GROUP_ID,
};
use crate::sync_folder::{should_ignore_path, SyncFolder, PINNED_DIR_NAME, SNIPPETS_DIR_NAME};

#[derive(Debug, Clone)]
pub(super) struct SnippetIndexEntry {
    pub(super) summary: SnippetSummary,
    pub(super) indexed_body: String,
}

#[derive(Debug, Clone)]
pub(super) struct PendingClip {
    pub(super) rel_path: String,
    pub(super) disk_stat: FileStat,
    pub(super) sidecar_rel: Option<String>,
    pub(super) sidecar_stat: Option<FileStat>,
    pub(super) is_existing: bool,
}

pub(super) struct ClipClassification {
    pub(super) pending_clips: Vec<PendingClip>,
    pub(super) clips_to_remove: Vec<String>,
    pub(super) unchanged_tracked: HashMap<String, TrackedEntry>,
}

pub(super) fn classify_clip_changes(
    tracked: &HashMap<String, TrackedEntry>,
    snapshot: &DiskSnapshot,
    report: &mut ReconcileReport,
) -> ClipClassification {
    let mut pending_clips = Vec::new();
    let mut clips_to_remove = Vec::new();
    let mut unchanged_tracked = HashMap::new();

    for (rel_path, disk_stat) in &snapshot.clips {
        let sidecar_rel = sidecar_path_for(Path::new(rel_path))
            .ok()
            .map(|path| to_posix_relative_path(&path));
        let tracked_clip = tracked.get(rel_path);
        let sidecar_disk = sidecar_rel
            .as_deref()
            .and_then(|rel| snapshot.sidecars.get(rel))
            .copied();
        let sidecar_tracked = sidecar_rel.as_deref().and_then(|rel| tracked.get(rel));

        let clip_unchanged = tracked_clip
            .is_some_and(|entry| entry.entry_kind == EntryKind::Clip && entry.stat == *disk_stat);
        let sidecar_unchanged = match (sidecar_disk, sidecar_tracked) {
            (None, None) => true,
            (Some(d), Some(t)) => t.entry_kind == EntryKind::Sidecar && t.stat == d,
            _ => false,
        };

        if clip_unchanged && sidecar_unchanged {
            report.clips_unchanged += 1;
            unchanged_tracked.insert(
                rel_path.clone(),
                TrackedEntry {
                    entry_kind: EntryKind::Clip,
                    stat: *disk_stat,
                },
            );
            if let (Some(sc_rel), Some(sc_stat)) = (sidecar_rel, sidecar_disk) {
                unchanged_tracked.insert(
                    sc_rel,
                    TrackedEntry {
                        entry_kind: EntryKind::Sidecar,
                        stat: sc_stat,
                    },
                );
            }
        } else {
            pending_clips.push(PendingClip {
                rel_path: rel_path.clone(),
                disk_stat: *disk_stat,
                sidecar_rel,
                sidecar_stat: sidecar_disk,
                is_existing: tracked_clip.is_some(),
            });
        }
    }

    for (rel_path, entry) in tracked {
        if entry.entry_kind == EntryKind::Clip && !snapshot.clips.contains_key(rel_path) {
            clips_to_remove.push(rel_path.clone());
        }
    }

    ClipClassification {
        pending_clips,
        clips_to_remove,
        unchanged_tracked,
    }
}

pub(super) struct SnippetChangeStatus {
    pub(super) dirty: bool,
    pub(super) group_meta_changed: bool,
}

pub(super) fn detect_snippet_changes(
    tracked: &HashMap<String, TrackedEntry>,
    skipped_snippets: &HashMap<String, FileStat>,
    snapshot: &DiskSnapshot,
    db_group_ids: &HashSet<String>,
    folder: &SyncFolder,
) -> Result<SnippetChangeStatus, FoldclipError> {
    let group_meta_changed =
        has_entry_kind_changes(tracked, &snapshot.group_metas, EntryKind::GroupMeta);
    let mut dirty = has_snippet_file_changes(tracked, skipped_snippets, &snapshot.snippets)
        || group_meta_changed;

    // Empty group directories are invisible to tracked_files, so compare the on-disk group set
    // (mirroring scan emission) against cached snippet_groups rows.
    if !dirty {
        dirty = *db_group_ids != disk_snippet_group_ids(folder, skipped_snippets)?;
    }

    Ok(SnippetChangeStatus {
        dirty,
        group_meta_changed,
    })
}

pub(super) struct SnippetUpdatePlan {
    pub(super) groups: Vec<crate::model::SnippetGroup>,
    pub(super) entries: Vec<SnippetIndexEntry>,
    pub(super) upserted_snippets: Vec<SnippetIndexEntry>,
    pub(super) removed_snippet_paths: Vec<String>,
    pub(super) next_snippet_tracked: HashMap<String, TrackedEntry>,
    pub(super) next_skipped_snippets: HashMap<String, FileStat>,
    pub(super) warnings: Vec<ReconcileWarning>,
    pub(super) snippets_added: usize,
    pub(super) snippets_updated: usize,
    pub(super) snippets_unchanged: usize,
    pub(super) snippets_removed: usize,
}

pub(super) fn build_snippet_update_plan(
    folder: &SyncFolder,
    tracked: &HashMap<String, TrackedEntry>,
    snapshot: &DiskSnapshot,
) -> Result<SnippetUpdatePlan, FoldclipError> {
    let catalog = scan_snippets(folder)?;
    let mut warnings = Vec::new();
    let mut next_skipped_snippets = HashMap::new();
    for warning in catalog.warnings {
        if warning.kind == SnippetWarningKind::SkippedFile {
            if let Some(stat) = snapshot.snippets.get(&warning.relative_path) {
                next_skipped_snippets.insert(warning.relative_path.clone(), *stat);
            }
        }
        warnings.push(ReconcileWarning {
            relative_path: warning.relative_path,
            kind: map_snippet_warning_kind(warning.kind),
            message: warning.message,
        });
    }

    let mut old_snippet_paths: HashSet<String> = tracked
        .iter()
        .filter(|(_, entry)| entry.entry_kind == EntryKind::Snippet)
        .map(|(path, _)| path.clone())
        .collect();

    let mut entries = Vec::with_capacity(catalog.snippets.len());
    let mut upserted_snippets = Vec::new();
    let mut next_snippet_tracked = HashMap::new();
    let mut snippets_added = 0;
    let mut snippets_updated = 0;
    let mut snippets_unchanged = 0;

    for snippet in catalog.snippets {
        let rel = snippet.summary.relative_path.clone();
        let existed = old_snippet_paths.remove(&rel);
        if let Some(stat) = snapshot.snippets.get(&rel) {
            next_snippet_tracked.insert(
                rel.clone(),
                TrackedEntry {
                    entry_kind: EntryKind::Snippet,
                    stat: *stat,
                },
            );
        }

        let indexed_body = truncate_for_index(&snippet.body);
        let entry = SnippetIndexEntry {
            summary: snippet.summary,
            indexed_body,
        };

        if !existed {
            snippets_added += 1;
            upserted_snippets.push(entry.clone());
        } else {
            let file_unchanged = tracked
                .get(&rel)
                .zip(snapshot.snippets.get(&rel))
                .is_some_and(|(t, d)| t.stat == *d);
            let meta_changed = has_ancestor_group_meta_changed(&rel, tracked, snapshot);
            if file_unchanged && !meta_changed {
                snippets_unchanged += 1;
            } else {
                snippets_updated += 1;
                upserted_snippets.push(entry.clone());
            }
        }
        entries.push(entry);
    }

    for (rel_path, stat) in &snapshot.group_metas {
        next_snippet_tracked.insert(
            rel_path.clone(),
            TrackedEntry {
                entry_kind: EntryKind::GroupMeta,
                stat: *stat,
            },
        );
    }

    let mut removed_snippet_paths: Vec<String> = old_snippet_paths.into_iter().collect();
    removed_snippet_paths.sort();
    let snippets_removed = removed_snippet_paths.len();

    Ok(SnippetUpdatePlan {
        groups: catalog.groups,
        entries,
        upserted_snippets,
        removed_snippet_paths,
        next_snippet_tracked,
        next_skipped_snippets,
        warnings,
        snippets_added,
        snippets_updated,
        snippets_unchanged,
        snippets_removed,
    })
}

impl LocalCache {
    /// Incrementally reconciles the on-disk `Sync Folder` state into `Local Cache` inside a single
    /// SQLite transaction.
    ///
    /// Performs a fast `stat`-only traversal first (filtering strictly on paths relative to
    /// `folder.root()`), skips unchanged files, streams new/modified clips one at a time inside
    /// the transaction (truncating > 2 MiB text FTS payloads to 64 KiB) to stay within the memory
    /// budget, and removes deleted entries.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::Io`] if directory traversal fails, [`FoldclipError::InvalidPath`]
    /// on malformed `Sync Folder` paths, or [`FoldclipError::LocalCache`] on SQLite failures.
    pub fn reconcile(
        &mut self,
        folder: &SyncFolder,
        config: &SyncConfig,
    ) -> Result<ReconcileReport, FoldclipError> {
        self.reconcile_collecting_history_additions(folder, config)
            .map(|(report, _)| report)
    }

    /// Reconciles and returns the newly added `History Clip` relative paths alongside the report.
    pub(crate) fn reconcile_collecting_history_additions(
        &mut self,
        folder: &SyncFolder,
        config: &SyncConfig,
    ) -> Result<(ReconcileReport, Vec<String>), FoldclipError> {
        let tracked = self.load_tracked_entries()?;
        let snapshot = scan_disk_snapshot(folder)?;

        let mut report = ReconcileReport::default();
        let mut added_history_paths = Vec::new();

        // Phase 1: Classify clips purely from stat + paired sidecar stat (no file reads).
        let classification = classify_clip_changes(&tracked, &snapshot, &mut report);
        let pending_clips = classification.pending_clips;
        let clips_to_remove = classification.clips_to_remove;
        let mut next_tracked = classification.unchanged_tracked;

        // Phase 2: Check whether any snippet or group metadata file (including conflict copies) changed.
        let db_group_ids = self.load_snippet_group_ids()?;
        let snippet_status = detect_snippet_changes(
            &tracked,
            &self.skipped_snippets,
            &snapshot,
            &db_group_ids,
            folder,
        )?;
        let snippets_dirty = snippet_status.dirty;
        let group_meta_changed = snippet_status.group_meta_changed;

        if !snippets_dirty {
            let mut unchanged = 0usize;
            for (rel_path, stat) in &snapshot.snippets {
                if self.skipped_snippets.contains_key(rel_path) {
                    continue;
                }
                unchanged += 1;
                next_tracked.insert(
                    rel_path.clone(),
                    TrackedEntry {
                        entry_kind: EntryKind::Snippet,
                        stat: *stat,
                    },
                );
            }
            report.snippets_unchanged = unchanged;
            for (rel_path, stat) in &snapshot.group_metas {
                next_tracked.insert(
                    rel_path.clone(),
                    TrackedEntry {
                        entry_kind: EntryKind::GroupMeta,
                        stat: *stat,
                    },
                );
            }
        }

        let first_thumbnail_sync = !self.thumbnails_backfilled;
        if pending_clips.is_empty() && clips_to_remove.is_empty() && !snippets_dirty {
            if first_thumbnail_sync {
                self.backfill_missing_thumbnails(folder, config)?;
                self.thumbnails_backfilled = true;
            }
            self.bump_mutation_generation();
            return Ok((report, added_history_paths));
        }

        // Phase 3: Execute all reads and mutations inside one SQLite transaction, streaming one
        // clip at a time so at most a single clip payload resides in memory concurrently.
        let tx = self.conn.transaction().map_err(sqlite_err)?;
        let mut thumbnail_hashes_to_prune: HashSet<String> = HashSet::new();
        let mut thumbnails_to_generate: Vec<(PathBuf, String)> = Vec::new();

        for rel in &clips_to_remove {
            if let Some(removed) = delete_clip_row(&tx, rel)? {
                if removed.kind == ClipKind::Image {
                    thumbnail_hashes_to_prune.insert(removed.hash);
                }
            }
            report.clips_removed += 1;
            record_removed_zone(&mut report, rel);
        }

        for item in pending_clips {
            let mut clip_warnings = Vec::new();
            match inspect_clip_for_index(
                folder,
                config,
                Path::new(&item.rel_path),
                Some(&mut clip_warnings),
            ) {
                Ok(indexed) => {
                    if let Some(removed) = upsert_clip_row(&tx, &indexed)? {
                        if removed.kind == ClipKind::Image {
                            thumbnail_hashes_to_prune.insert(removed.hash);
                        }
                    }
                    if indexed.parsed.kind == ClipKind::Image {
                        thumbnails_to_generate.push((
                            folder.root().join(&indexed.parsed.relative_path),
                            indexed.parsed.hash.clone(),
                        ));
                    }
                    if item.is_existing {
                        report.clips_updated += 1;
                        record_updated_zone(&mut report, &item.rel_path);
                    } else {
                        report.clips_added += 1;
                        record_added_zone(&mut report, &item.rel_path);
                        if !clip_is_pinned(&item.rel_path) {
                            added_history_paths.push(item.rel_path.clone());
                        }
                    }
                    next_tracked.insert(
                        item.rel_path,
                        TrackedEntry {
                            entry_kind: EntryKind::Clip,
                            stat: item.disk_stat,
                        },
                    );
                    if let (Some(sc_rel), Some(sc_stat)) = (item.sidecar_rel, item.sidecar_stat) {
                        next_tracked.insert(
                            sc_rel,
                            TrackedEntry {
                                entry_kind: EntryKind::Sidecar,
                                stat: sc_stat,
                            },
                        );
                    }
                }
                Err(err) => {
                    if let Some(warning) = clip_error_to_warning(&item.rel_path, &err) {
                        report.warnings.push(warning);
                    }
                    if item.is_existing {
                        if let Some(removed) = delete_clip_row(&tx, &item.rel_path)? {
                            if removed.kind == ClipKind::Image {
                                thumbnail_hashes_to_prune.insert(removed.hash);
                            }
                        }
                        report.clips_removed += 1;
                        record_removed_zone(&mut report, &item.rel_path);
                    }
                }
            }

            for warning in clip_warnings {
                report.warnings.push(ReconcileWarning {
                    relative_path: warning.relative_path,
                    kind: map_clip_warning_kind(warning.kind),
                    message: warning.message,
                });
            }
        }

        let mut next_skipped_snippets: Option<HashMap<String, FileStat>> = None;
        if snippets_dirty {
            let plan = build_snippet_update_plan(folder, &tracked, &snapshot)?;
            report.warnings.extend(plan.warnings);
            report.snippets_added += plan.snippets_added;
            report.snippets_updated += plan.snippets_updated;
            report.snippets_unchanged += plan.snippets_unchanged;
            report.snippets_removed = plan.snippets_removed;
            next_tracked.extend(plan.next_snippet_tracked);
            next_skipped_snippets = Some(plan.next_skipped_snippets);

            apply_snippet_group_changes(&tx, &plan.groups)?;
            if group_meta_changed {
                replace_all_snippets(&tx, &plan.entries)?;
            } else {
                apply_snippet_changes(&tx, &plan.removed_snippet_paths, &plan.upserted_snippets)?;
            }
        }

        sync_tracked_files(&tx, &tracked, &next_tracked)?;
        tx.commit().map_err(sqlite_err)?;
        if let Some(skipped) = next_skipped_snippets {
            self.skipped_snippets = skipped;
        }
        self.bump_mutation_generation();

        for hash in thumbnail_hashes_to_prune {
            self.prune_thumbnail_if_unreferenced(&hash)?;
        }
        if first_thumbnail_sync {
            self.backfill_missing_thumbnails(folder, config)?;
            self.thumbnails_backfilled = true;
        } else {
            for (source_path, hash) in thumbnails_to_generate {
                self.enqueue_thumbnail(&source_path, &hash, config)?;
            }
        }

        Ok((report, added_history_paths))
    }

    pub(super) fn load_snippet_group_ids(&self) -> Result<HashSet<String>, FoldclipError> {
        let mut db_ids: HashSet<String> = HashSet::new();
        let mut stmt = self
            .conn
            .prepare("SELECT id FROM snippet_groups")
            .map_err(sqlite_err)?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(sqlite_err)?;
        for row in rows {
            db_ids.insert(row.map_err(sqlite_err)?);
        }
        Ok(db_ids)
    }
}

/// Collects the snippet-group ids implied by directory structure alone, mirroring
/// `scan_directory` emission rules without reading any file bodies: a group is emitted
/// when it directly contains a supported snippet file, a `_folder.toml`, or (top-level
/// only) has no child directories; the root group is emitted when it directly contains
/// a supported snippet file.
fn disk_snippet_group_ids(
    folder: &SyncFolder,
    skipped_snippets: &HashMap<String, FileStat>,
) -> Result<HashSet<String>, FoldclipError> {
    let mut ids = HashSet::new();
    let snippets_dir = folder.snippets_dir();
    if !snippets_dir.exists() {
        return Ok(ids);
    }
    collect_group_ids(&snippets_dir, None, skipped_snippets, &mut ids)?;
    Ok(ids)
}

fn collect_group_ids(
    dir: &Path,
    rel_under_snippets: Option<String>,
    skipped_snippets: &HashMap<String, FileStat>,
    ids: &mut HashSet<String>,
) -> Result<(), FoldclipError> {
    let mut has_snippet = false;
    let mut has_meta = false;
    let mut child_dirs: Vec<(PathBuf, String)> = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let rel_from_root = match &rel_under_snippets {
            None => PathBuf::from(SNIPPETS_DIR_NAME).join(&name),
            Some(rel) => PathBuf::from(SNIPPETS_DIR_NAME).join(rel).join(&name),
        };
        if should_ignore_path(&rel_from_root) {
            continue;
        }
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            let child_rel = match &rel_under_snippets {
                None => name,
                Some(rel) => format!("{rel}/{name}"),
            };
            child_dirs.push((entry.path(), child_rel));
        } else if file_type.is_file() {
            if name == FOLDER_META_FILE_NAME {
                has_meta = true;
            } else if entry
                .path()
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(is_supported_snippet_extension)
            {
                let rel_posix = match &rel_under_snippets {
                    None => format!("{SNIPPETS_DIR_NAME}/{name}"),
                    Some(rel) => format!("{SNIPPETS_DIR_NAME}/{rel}/{name}"),
                };
                if !skipped_snippets.contains_key(&rel_posix) {
                    has_snippet = true;
                }
            }
        }
    }

    match &rel_under_snippets {
        None => {
            if has_snippet {
                ids.insert(UNCATEGORIZED_GROUP_ID.to_owned());
            }
        }
        Some(rel) => {
            let is_top_level = !rel.contains('/');
            if has_snippet || has_meta || (is_top_level && child_dirs.is_empty()) {
                ids.insert(format!("{SNIPPETS_DIR_NAME}/{rel}"));
            }
        }
    }

    for (child_path, child_rel) in child_dirs {
        collect_group_ids(&child_path, Some(child_rel), skipped_snippets, ids)?;
    }
    Ok(())
}

fn has_snippet_file_changes(
    tracked: &HashMap<String, TrackedEntry>,
    skipped_snippets: &HashMap<String, FileStat>,
    disk: &HashMap<String, FileStat>,
) -> bool {
    let tracked_matches = tracked.iter().all(|(path, entry)| {
        entry.entry_kind != EntryKind::Snippet
            || disk.get(path).is_some_and(|stat| *stat == entry.stat)
    });
    if !tracked_matches {
        return true;
    }
    let skipped_matches = skipped_snippets
        .iter()
        .all(|(path, stat)| disk.get(path).is_some_and(|disk_stat| disk_stat == stat));
    if !skipped_matches {
        return true;
    }
    disk.iter().any(|(path, stat)| {
        let matches_tracked = tracked
            .get(path)
            .is_some_and(|entry| entry.entry_kind == EntryKind::Snippet && entry.stat == *stat);
        let matches_skipped = skipped_snippets.get(path) == Some(stat);
        !matches_tracked && !matches_skipped
    })
}

pub(super) fn has_entry_kind_changes(
    tracked: &HashMap<String, TrackedEntry>,
    disk: &HashMap<String, FileStat>,
    kind: EntryKind,
) -> bool {
    let tracked_count = tracked
        .values()
        .filter(|entry| entry.entry_kind == kind)
        .count();
    if tracked_count != disk.len() {
        return true;
    }
    disk.iter().any(|(path, stat)| {
        tracked
            .get(path)
            .is_none_or(|entry| entry.entry_kind != kind || entry.stat != *stat)
    })
}

fn has_ancestor_group_meta_changed(
    snippet_rel_path: &str,
    tracked: &HashMap<String, TrackedEntry>,
    snapshot: &DiskSnapshot,
) -> bool {
    let Some((dir_part, _)) = snippet_rel_path.rsplit_once('/') else {
        return false;
    };
    let mut current = dir_part;
    while current != SNIPPETS_DIR_NAME
        && current
            .strip_prefix(SNIPPETS_DIR_NAME)
            .is_some_and(|rest| rest.starts_with('/'))
    {
        let meta_rel = format!("{current}/{FOLDER_META_FILE_NAME}");
        let same = match (snapshot.group_metas.get(&meta_rel), tracked.get(&meta_rel)) {
            (None, None) => true,
            (Some(d), Some(t)) => t.entry_kind == EntryKind::GroupMeta && t.stat == *d,
            _ => false,
        };
        if !same {
            return true;
        }
        match current.rsplit_once('/') {
            Some((parent, _)) => current = parent,
            None => break,
        }
    }
    false
}

fn truncate_for_index(text: &str) -> String {
    if u64::try_from(text.len()).is_ok_and(|len| len <= LARGE_TEXT_INDEX_THRESHOLD_BYTES) {
        return text.to_owned();
    }
    let mut out = String::with_capacity(MAX_LARGE_TEXT_INDEX_BYTES);
    let _ = append_bounded_utf8(&mut out, text, MAX_LARGE_TEXT_INDEX_BYTES);
    out
}

pub(super) fn clip_is_pinned(rel_path: &str) -> bool {
    rel_path
        .strip_prefix(PINNED_DIR_NAME)
        .is_some_and(|rest| rest.starts_with('/'))
}

pub(super) fn record_added_zone(report: &mut ReconcileReport, rel_path: &str) {
    if clip_is_pinned(rel_path) {
        report.pinned_added += 1;
    } else {
        report.history_added += 1;
    }
}

pub(super) fn record_updated_zone(report: &mut ReconcileReport, rel_path: &str) {
    if clip_is_pinned(rel_path) {
        report.pinned_updated += 1;
    } else {
        report.history_updated += 1;
    }
}

pub(super) fn record_removed_zone(report: &mut ReconcileReport, rel_path: &str) {
    if clip_is_pinned(rel_path) {
        report.pinned_removed += 1;
    } else {
        report.history_removed += 1;
    }
}

pub(super) fn map_clip_warning_kind(kind: ClipWarningKind) -> ReconcileWarningKind {
    match kind {
        ClipWarningKind::InvalidUtf8 => ReconcileWarningKind::InvalidUtf8,
        ClipWarningKind::PayloadTooLarge => ReconcileWarningKind::PayloadTooLarge,
        ClipWarningKind::InvalidImage => ReconcileWarningKind::InvalidImage,
        ClipWarningKind::InvalidSidecar => ReconcileWarningKind::InvalidSidecar,
        ClipWarningKind::UnreadableFile => ReconcileWarningKind::UnreadableFile,
    }
}

pub(super) fn map_snippet_warning_kind(kind: SnippetWarningKind) -> ReconcileWarningKind {
    match kind {
        SnippetWarningKind::GroupMetadataConflict => ReconcileWarningKind::ConflictSnippet,
        SnippetWarningKind::SkippedFile => ReconcileWarningKind::InvalidSnippetMetadata,
    }
}

pub(super) fn clip_error_to_warning(
    relative_path: &str,
    err: &FoldclipError,
) -> Option<ReconcileWarning> {
    let kind = match err {
        FoldclipError::InvalidUtf8 { .. } => ReconcileWarningKind::InvalidUtf8,
        FoldclipError::PayloadTooLarge { .. } => ReconcileWarningKind::PayloadTooLarge,
        FoldclipError::InvalidImage(_) => ReconcileWarningKind::InvalidImage,
        FoldclipError::Io(_) => ReconcileWarningKind::UnreadableFile,
        _ => return None,
    };
    Some(ReconcileWarning {
        relative_path: relative_path.to_owned(),
        kind,
        message: err.to_string(),
    })
}
