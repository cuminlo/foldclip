use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use rusqlite::Transaction;

use super::reconcile::{
    build_snippet_update_plan, classify_clip_changes, clip_error_to_warning, clip_is_pinned,
    detect_snippet_changes, map_clip_warning_kind, record_added_zone, record_removed_zone,
    record_updated_zone, PendingClip, SnippetUpdatePlan,
};
use super::schema::sqlite_err;
use super::snapshot::{scan_disk_snapshot, EntryKind, TrackedEntry};
use super::store::{
    apply_snippet_changes, apply_snippet_group_changes, apply_tracked_file_delta, delete_clip_row,
    replace_all_snippets, upsert_clip_row,
};
use super::{LocalCache, ReconcileReport, ReconcileWarning, SyncAutoCopyCandidate};
use crate::clip::to_posix_relative_path;
use crate::clip_scan::{inspect_clip_for_index, IndexedClipData};
use crate::config::SyncConfig;
use crate::error::FoldclipError;
use crate::model::ClipKind;
use crate::sidecar::sidecar_path_for;
use crate::sync_folder::SyncFolder;

/// Upper bound on accumulated indexed text bytes buffered in memory for one batch commit.
const RECONCILE_BATCH_MAX_INDEXED_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Default)]
pub(crate) struct SplitReconcileOutcome {
    pub(crate) report: ReconcileReport,
    pub(crate) aborted_stale: bool,
    pub(crate) sync_auto_copy: Option<SyncAutoCopyCandidate>,
}

enum ParsedPendingClip {
    Indexed {
        item: PendingClip,
        indexed: Box<IndexedClipData>,
        warnings: Vec<ReconcileWarning>,
    },
    Failed {
        item: PendingClip,
        warnings: Vec<ReconcileWarning>,
    },
}

pub(crate) fn reconcile_split(
    cache: &Mutex<LocalCache>,
    folder: &SyncFolder,
    config: &SyncConfig,
    batch_size: usize,
    stop_flag: Option<&AtomicBool>,
) -> Result<SplitReconcileOutcome, FoldclipError> {
    reconcile_split_with_hooks(
        cache,
        folder,
        config,
        batch_size,
        stop_flag,
        &|| {},
        &|_| {},
    )
}

fn is_stopped(stop_flag: Option<&AtomicBool>) -> bool {
    stop_flag.is_some_and(|flag| flag.load(Ordering::Acquire))
}

struct SplitReconcileSession<'a> {
    cache: &'a Mutex<LocalCache>,
    folder: &'a SyncFolder,
    config: &'a SyncConfig,
    tracked: HashMap<String, TrackedEntry>,
    first_thumbnail_sync: bool,
    expected_gen: u64,
    report: ReconcileReport,
    added_history_paths: Vec<String>,
    committed_batches: usize,
    on_after_batch: &'a dyn Fn(usize),
}

impl<'a> SplitReconcileSession<'a> {
    /// Acquires `LocalCache`, verifies `mutation_generation == expected_gen`, runs `op` inside
    /// one SQLite transaction, commits, and advances `mutation_generation`. Returns `Ok(false)`
    /// without mutating SQLite when a concurrent write/delete invalidated the snapshot.
    fn commit_checked_tx<T>(
        &mut self,
        op: impl FnOnce(&Transaction<'_>, &HashMap<String, TrackedEntry>) -> Result<T, FoldclipError>,
        post_commit: impl FnOnce(&mut LocalCache, &mut ReconcileReport, T) -> Result<(), FoldclipError>,
    ) -> Result<bool, FoldclipError> {
        let mut guard = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.mutation_generation() != self.expected_gen {
            return Ok(false);
        }

        let payload = {
            let tx = guard.conn.transaction().map_err(sqlite_err)?;
            let out = op(&tx, &self.tracked)?;
            tx.commit().map_err(sqlite_err)?;
            out
        };

        guard.bump_mutation_generation();
        self.expected_gen = guard.mutation_generation();
        post_commit(&mut guard, &mut self.report, payload)?;
        drop(guard);

        self.committed_batches += 1;
        (self.on_after_batch)(self.committed_batches);
        Ok(true)
    }

    fn commit_removal_batch(&mut self, chunk: &[String]) -> Result<bool, FoldclipError> {
        self.commit_checked_tx(
            |tx, tracked| {
                let mut thumbnail_hashes_to_prune = HashSet::new();
                let mut tracked_deletes = Vec::with_capacity(chunk.len());
                let mut removed_paths = Vec::with_capacity(chunk.len());

                for rel in chunk {
                    if let Some(removed) = delete_clip_row(tx, rel)? {
                        if removed.kind == ClipKind::Image {
                            thumbnail_hashes_to_prune.insert(removed.hash);
                        }
                    }
                    tracked_deletes.push(rel.clone());
                    if let Ok(sc_rel) = sidecar_path_for(Path::new(rel)) {
                        let sc_rel_str = to_posix_relative_path(&sc_rel);
                        if tracked.contains_key(&sc_rel_str) {
                            tracked_deletes.push(sc_rel_str);
                        }
                    }
                    removed_paths.push(rel.clone());
                }
                apply_tracked_file_delta(tx, &tracked_deletes, &[])?;
                Ok((removed_paths, thumbnail_hashes_to_prune))
            },
            |guard, report, (removed_paths, thumbnail_hashes_to_prune)| {
                for rel in removed_paths {
                    report.clips_removed += 1;
                    record_removed_zone(report, &rel);
                }
                for hash in thumbnail_hashes_to_prune {
                    guard.prune_thumbnail_if_unreferenced(&hash)?;
                }
                Ok(())
            },
        )
    }

    fn commit_orphan_sidecars_batch(&mut self, chunk: &[String]) -> Result<bool, FoldclipError> {
        self.commit_checked_tx(
            |tx, _| {
                apply_tracked_file_delta(tx, chunk, &[])?;
                Ok(())
            },
            |_, _, ()| Ok(()),
        )
    }

    fn commit_pending_clip_batch(
        &mut self,
        batch: &mut Vec<ParsedPendingClip>,
    ) -> Result<bool, FoldclipError> {
        let items = std::mem::take(batch);
        let folder = self.folder;
        let config = self.config;
        let first_thumbnail_sync = self.first_thumbnail_sync;
        let mut added_history_paths = Vec::new();

        let committed = self.commit_checked_tx(
            |tx, tracked| {
                let mut thumbnail_hashes_to_prune = HashSet::new();
                let mut thumbnails_to_generate = Vec::new();
                let mut tracked_deletes = Vec::new();
                let mut tracked_upserts = Vec::new();
                let mut added_paths = Vec::new();
                let mut updated_paths = Vec::new();
                let mut removed_paths = Vec::new();
                let mut batch_warnings = Vec::new();

                for entry in items {
                    match entry {
                        ParsedPendingClip::Indexed {
                            item,
                            indexed,
                            warnings,
                        } => {
                            if let Some(removed) = upsert_clip_row(tx, &indexed)? {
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
                                updated_paths.push(item.rel_path.clone());
                            } else {
                                added_paths.push(item.rel_path.clone());
                            }
                            tracked_upserts.push((
                                item.rel_path,
                                TrackedEntry {
                                    entry_kind: EntryKind::Clip,
                                    stat: item.disk_stat,
                                },
                            ));
                            match (item.sidecar_rel, item.sidecar_stat) {
                                (Some(sc_rel), Some(sc_stat)) => {
                                    tracked_upserts.push((
                                        sc_rel,
                                        TrackedEntry {
                                            entry_kind: EntryKind::Sidecar,
                                            stat: sc_stat,
                                        },
                                    ));
                                }
                                (Some(sc_rel), None) if tracked.contains_key(&sc_rel) => {
                                    tracked_deletes.push(sc_rel);
                                }
                                _ => {}
                            }
                            batch_warnings.extend(warnings);
                        }
                        ParsedPendingClip::Failed { item, warnings } => {
                            batch_warnings.extend(warnings);
                            if item.is_existing {
                                if let Some(removed) = delete_clip_row(tx, &item.rel_path)? {
                                    if removed.kind == ClipKind::Image {
                                        thumbnail_hashes_to_prune.insert(removed.hash);
                                    }
                                }
                                tracked_deletes.push(item.rel_path.clone());
                                removed_paths.push(item.rel_path);
                            }
                            if let Some(sc_rel) = item.sidecar_rel {
                                if tracked.contains_key(&sc_rel) {
                                    tracked_deletes.push(sc_rel);
                                }
                            }
                        }
                    }
                }
                apply_tracked_file_delta(tx, &tracked_deletes, &tracked_upserts)?;
                Ok((
                    added_paths,
                    updated_paths,
                    removed_paths,
                    batch_warnings,
                    thumbnail_hashes_to_prune,
                    thumbnails_to_generate,
                ))
            },
            |guard,
             report,
             (
                added_paths,
                updated_paths,
                removed_paths,
                batch_warnings,
                thumbnail_hashes_to_prune,
                thumbnails_to_generate,
            )| {
                for rel in added_paths {
                    report.clips_added += 1;
                    let is_history = !clip_is_pinned(&rel);
                    record_added_zone(report, &rel);
                    if is_history {
                        added_history_paths.push(rel);
                    }
                }
                for rel in updated_paths {
                    report.clips_updated += 1;
                    record_updated_zone(report, &rel);
                }
                for rel in removed_paths {
                    report.clips_removed += 1;
                    record_removed_zone(report, &rel);
                }
                report.warnings.extend(batch_warnings);

                for hash in thumbnail_hashes_to_prune {
                    guard.prune_thumbnail_if_unreferenced(&hash)?;
                }
                if !first_thumbnail_sync {
                    for (source_path, hash) in thumbnails_to_generate {
                        guard.enqueue_thumbnail(&source_path, &hash, config)?;
                    }
                }
                Ok(())
            },
        )?;
        if committed {
            self.added_history_paths.extend(added_history_paths);
        }
        Ok(committed)
    }

    fn commit_snippet_plan(
        &mut self,
        plan: SnippetUpdatePlan,
        group_meta_changed: bool,
    ) -> Result<bool, FoldclipError> {
        let tracked_deletes: Vec<String> = self
            .tracked
            .iter()
            .filter(|(path, entry)| {
                matches!(entry.entry_kind, EntryKind::Snippet | EntryKind::GroupMeta)
                    && !plan.next_snippet_tracked.contains_key(*path)
            })
            .map(|(path, _)| path.clone())
            .collect();

        let tracked_upserts: Vec<(String, TrackedEntry)> = plan
            .next_snippet_tracked
            .iter()
            .filter(|(path, entry)| self.tracked.get(*path) != Some(*entry))
            .map(|(path, entry)| (path.clone(), *entry))
            .collect();

        let next_skipped_snippets = plan.next_skipped_snippets;
        self.commit_checked_tx(
            |tx, _| {
                apply_snippet_group_changes(tx, &plan.groups)?;
                if group_meta_changed {
                    replace_all_snippets(tx, &plan.entries)?;
                } else {
                    apply_snippet_changes(
                        tx,
                        &plan.removed_snippet_paths,
                        &plan.upserted_snippets,
                    )?;
                }
                apply_tracked_file_delta(tx, &tracked_deletes, &tracked_upserts)?;
                Ok(())
            },
            |guard, report, ()| {
                guard.skipped_snippets = next_skipped_snippets;
                report.warnings.extend(plan.warnings);
                report.snippets_added += plan.snippets_added;
                report.snippets_updated += plan.snippets_updated;
                report.snippets_unchanged += plan.snippets_unchanged;
                report.snippets_removed = plan.snippets_removed;
                Ok(())
            },
        )
    }

    fn finish_thumbnail_backfill(&mut self) -> Result<(), FoldclipError> {
        if self.first_thumbnail_sync {
            let mut guard = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
            if !guard.thumbnails_backfilled {
                guard.backfill_missing_thumbnails(self.folder, self.config)?;
                guard.thumbnails_backfilled = true;
            }
        }
        Ok(())
    }

    fn stale_abort(self) -> Result<SplitReconcileOutcome, FoldclipError> {
        let sync_auto_copy = if self.added_history_paths.is_empty() {
            None
        } else {
            let guard = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
            guard.sync_auto_copy_candidate(&self.added_history_paths)?
        };
        Ok(SplitReconcileOutcome {
            report: self.report,
            aborted_stale: true,
            sync_auto_copy,
        })
    }

    fn complete(
        self,
        evaluate_sync_auto_copy: bool,
    ) -> Result<SplitReconcileOutcome, FoldclipError> {
        let sync_auto_copy = if evaluate_sync_auto_copy {
            let guard = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
            guard.sync_auto_copy_candidate(&self.added_history_paths)?
        } else {
            None
        };
        Ok(SplitReconcileOutcome {
            report: self.report,
            aborted_stale: false,
            sync_auto_copy,
        })
    }
}

pub(crate) fn reconcile_split_with_hooks(
    cache: &Mutex<LocalCache>,
    folder: &SyncFolder,
    config: &SyncConfig,
    batch_size: usize,
    stop_flag: Option<&AtomicBool>,
    on_after_snapshot: &dyn Fn(),
    on_after_batch: &dyn Fn(usize),
) -> Result<SplitReconcileOutcome, FoldclipError> {
    let batch_size = batch_size.max(1);

    // Phase 1: Briefly lock LocalCache to read tracked_files, skipped snippets, group ids, and generation.
    let (tracked, skipped_snippets, db_snippet_group_ids, first_thumbnail_sync, expected_gen) = {
        let guard = cache.lock().unwrap_or_else(PoisonError::into_inner);
        (
            guard.load_tracked_entries()?,
            guard.skipped_snippets.clone(),
            guard.load_snippet_group_ids()?,
            !guard.thumbnails_backfilled,
            guard.mutation_generation(),
        )
    };

    if is_stopped(stop_flag) {
        return Ok(SplitReconcileOutcome::default());
    }

    // Phase 2: Unlocked disk stat traversal and diff classification.
    let snapshot = scan_disk_snapshot(folder)?;
    on_after_snapshot();

    if is_stopped(stop_flag) {
        return Ok(SplitReconcileOutcome::default());
    }

    let mut report = ReconcileReport::default();
    let classification = classify_clip_changes(&tracked, &snapshot, &mut report);

    let handled_sidecars: HashSet<String> = classification
        .pending_clips
        .iter()
        .filter_map(|item| item.sidecar_rel.clone())
        .chain(
            classification
                .clips_to_remove
                .iter()
                .filter_map(|rel| sidecar_path_for(Path::new(rel)).ok())
                .map(|path| to_posix_relative_path(&path)),
        )
        .collect();

    let orphan_sidecars: Vec<String> = tracked
        .iter()
        .filter(|(rel, entry)| {
            entry.entry_kind == EntryKind::Sidecar
                && !snapshot.sidecars.contains_key(*rel)
                && !handled_sidecars.contains(*rel)
        })
        .map(|(rel, _)| rel.clone())
        .collect();

    let snippet_status = detect_snippet_changes(
        &tracked,
        &skipped_snippets,
        &snapshot,
        &db_snippet_group_ids,
        folder,
    )?;
    if !snippet_status.dirty {
        report.snippets_unchanged = snapshot
            .snippets
            .keys()
            .filter(|path| !skipped_snippets.contains_key(*path))
            .count();
    }

    let mut session = SplitReconcileSession {
        cache,
        folder,
        config,
        tracked,
        first_thumbnail_sync,
        expected_gen,
        report,
        added_history_paths: Vec::new(),
        committed_batches: 0,
        on_after_batch,
    };

    if classification.pending_clips.is_empty()
        && classification.clips_to_remove.is_empty()
        && orphan_sidecars.is_empty()
        && !snippet_status.dirty
    {
        session.finish_thumbnail_backfill()?;
        return session.complete(true);
    }

    // Phase 3a: Commit removed clips (and orphan sidecar entries) in bounded batches.
    for chunk in classification.clips_to_remove.chunks(batch_size) {
        if is_stopped(stop_flag) {
            return session.complete(false);
        }
        if !session.commit_removal_batch(chunk)? {
            return session.stale_abort();
        }
    }

    for chunk in orphan_sidecars.chunks(batch_size) {
        if is_stopped(stop_flag) {
            return session.complete(false);
        }
        if !session.commit_orphan_sidecars_batch(chunk)? {
            return session.stale_abort();
        }
    }

    // Phase 3b: Parse pending clips unlocked, then commit in bounded batches with lock released
    // between batches. Enforce both count and byte limits before admitting another clip to
    // the batch so peak memory stays strictly bounded.
    let mut batch: Vec<ParsedPendingClip> = Vec::with_capacity(batch_size);
    let mut batch_indexed_bytes = 0usize;

    for item in classification.pending_clips {
        if is_stopped(stop_flag) {
            return session.complete(false);
        }

        let (parsed_item, item_bytes) = parse_pending_clip_unlocked(folder, config, item);
        if !batch.is_empty()
            && (batch.len() >= batch_size
                || batch_indexed_bytes.saturating_add(item_bytes)
                    > RECONCILE_BATCH_MAX_INDEXED_BYTES)
        {
            if !session.commit_pending_clip_batch(&mut batch)? {
                return session.stale_abort();
            }
            batch_indexed_bytes = 0;
        }

        batch_indexed_bytes = batch_indexed_bytes.saturating_add(item_bytes);
        batch.push(parsed_item);
    }

    if !batch.is_empty() {
        if is_stopped(stop_flag) {
            return session.complete(false);
        }
        if !session.commit_pending_clip_batch(&mut batch)? {
            return session.stale_abort();
        }
    }

    // Phase 3c: Scan snippets unlocked and commit in one brief locked transaction.
    if snippet_status.dirty {
        if is_stopped(stop_flag) {
            return session.complete(false);
        }
        let plan = build_snippet_update_plan(folder, &session.tracked, &snapshot)?;
        if !session.commit_snippet_plan(plan, snippet_status.group_meta_changed)? {
            return session.stale_abort();
        }
    }

    session.finish_thumbnail_backfill()?;
    session.complete(true)
}

fn parse_pending_clip_unlocked(
    folder: &SyncFolder,
    config: &SyncConfig,
    item: PendingClip,
) -> (ParsedPendingClip, usize) {
    let mut raw_warnings = Vec::new();
    let result = inspect_clip_for_index(
        folder,
        config,
        Path::new(&item.rel_path),
        Some(&mut raw_warnings),
    );
    let mut warnings: Vec<ReconcileWarning> = raw_warnings
        .into_iter()
        .map(|warning| ReconcileWarning {
            relative_path: warning.relative_path,
            kind: map_clip_warning_kind(warning.kind),
            message: warning.message,
        })
        .collect();

    match result {
        Ok(indexed) => {
            let item_bytes = indexed.indexed_text.len() + indexed.parsed.preview_text.len();
            (
                ParsedPendingClip::Indexed {
                    item,
                    indexed: Box::new(indexed),
                    warnings,
                },
                item_bytes,
            )
        }
        Err(err) => {
            if let Some(warning) = clip_error_to_warning(&item.rel_path, &err) {
                warnings.insert(0, warning);
            }
            (ParsedPendingClip::Failed { item, warnings }, 0)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Barrier, Mutex, PoisonError};
    use std::time::Duration;

    use tempfile::TempDir;

    use super::{reconcile_split, reconcile_split_with_hooks};
    use crate::clip::{delete_clip, write_text_history_clip, WriteClipOptions};
    use crate::config::{DisplayConfig, SyncConfig};
    use crate::local_cache::{LocalCache, SearchOptions};
    use crate::sync_folder::SyncFolder;

    fn setup() -> (TempDir, SyncFolder, SyncConfig, Arc<Mutex<LocalCache>>) {
        let dir = TempDir::new().expect("tempdir");
        let sync_root = dir.path().join("sync");
        let cache_root = dir.path().join("cache");
        let folder = SyncFolder::init(&sync_root).expect("init sync folder");
        let cache = LocalCache::open(&folder, &cache_root).expect("open cache");
        (
            dir,
            folder,
            SyncConfig::default(),
            Arc::new(Mutex::new(cache)),
        )
    }

    fn write_external_clip(folder: &SyncFolder, rel: &str, body: &str) {
        let abs = folder.root().join(rel);
        fs::create_dir_all(abs.parent().expect("parent")).expect("create dir");
        fs::write(&abs, body).expect("write clip");
    }

    #[test]
    fn queries_do_not_block_while_split_reconcile_scans_disk() {
        let (_dir, folder, config, cache) = setup();
        write_text_history_clip(
            &folder,
            &config,
            "existing clip",
            &WriteClipOptions::default(),
        )
        .expect("write existing");
        {
            let mut guard = cache.lock().unwrap_or_else(PoisonError::into_inner);
            guard
                .reconcile(&folder, &config)
                .expect("initial reconcile");
        }
        write_external_clip(
            &folder,
            "history/2026-01-01/120000000_aaaaaaaa.txt",
            "external during scan",
        );

        let scan_entered = Arc::new(Barrier::new(2));
        let allow_commit = Arc::new(Barrier::new(2));

        let cache_bg = Arc::clone(&cache);
        let folder_bg = folder.clone();
        let config_bg = config.clone();
        let scan_entered_bg = Arc::clone(&scan_entered);
        let allow_commit_bg = Arc::clone(&allow_commit);

        let handle = std::thread::spawn(move || {
            reconcile_split_with_hooks(
                &cache_bg,
                &folder_bg,
                &config_bg,
                100,
                None,
                &|| {
                    scan_entered_bg.wait();
                    allow_commit_bg.wait();
                },
                &|_| {},
            )
            .expect("split reconcile")
        });

        // Wait until background thread is paused in the unlocked scan phase.
        scan_entered.wait();

        // Foreground query must acquire the cache lock immediately without waiting on scan/commit.
        let start = std::time::Instant::now();
        let overview = {
            let guard = cache.lock().unwrap_or_else(PoisonError::into_inner);
            guard
                .query_history_overview(&DisplayConfig::default())
                .expect("query overview")
        };
        assert!(start.elapsed() < Duration::from_millis(200));
        assert_eq!(overview.total_history_count, 1);

        allow_commit.wait();
        let outcome = handle.join().expect("join");
        assert!(!outcome.aborted_stale);
        assert_eq!(outcome.report.clips_added, 1);
    }

    #[test]
    fn large_change_set_commits_in_batches_releasing_lock_between_batches() {
        let (_dir, folder, config, cache) = setup();
        for i in 0..12 {
            write_external_clip(
                &folder,
                &format!("history/2026-01-01/120000{i:03}_a{i:07}.txt"),
                &format!("batch item {i}"),
            );
        }

        let batch_callbacks = Arc::new(AtomicUsize::new(0));
        let batch_callbacks_clone = Arc::clone(&batch_callbacks);
        let cache_for_hook = Arc::clone(&cache);

        let outcome = reconcile_split_with_hooks(
            &cache,
            &folder,
            &config,
            5,
            None,
            &|| {},
            &move |_batch_idx| {
                batch_callbacks_clone.fetch_add(1, Ordering::Relaxed);
                // Lock must be released between batches, so try_lock succeeds immediately.
                let guard = cache_for_hook
                    .try_lock()
                    .expect("cache lock must be released between batches");
                drop(guard);
            },
        )
        .expect("batched split reconcile");

        assert!(!outcome.aborted_stale);
        assert_eq!(outcome.report.clips_added, 12);
        // 12 clips / batch_size 5 => 3 batches (5 + 5 + 2)
        assert_eq!(batch_callbacks.load(Ordering::Relaxed), 3);

        let guard = cache.lock().unwrap_or_else(PoisonError::into_inner);
        let results = guard
            .search("batch item", SearchOptions::default())
            .expect("search");
        assert_eq!(results.clips.len(), 12);
    }

    #[test]
    fn stale_abort_preserves_candidate_for_committed_external_addition() {
        let (_dir, folder, config, cache) = setup();
        write_external_clip(
            &folder,
            "history/2026-01-01/120000001_aaaaaaaa.txt",
            "first committed batch",
        );
        write_external_clip(
            &folder,
            "history/2026-01-01/120000002_bbbbbbbb.txt",
            "second stale batch",
        );

        let cache_for_hook = Arc::clone(&cache);
        let batch_callbacks = Arc::new(AtomicUsize::new(0));
        let batch_callbacks_clone = Arc::clone(&batch_callbacks);
        let outcome =
            reconcile_split_with_hooks(&cache, &folder, &config, 1, None, &|| {}, &move |_| {
                if batch_callbacks_clone.fetch_add(1, Ordering::Relaxed) == 0 {
                    let mut guard = cache_for_hook
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    guard.bump_mutation_generation();
                }
            })
            .expect("stale split reconcile");

        assert!(outcome.aborted_stale);
        assert_eq!(outcome.report.clips_added, 1);
        let candidate = outcome
            .sync_auto_copy
            .expect("committed external addition must still become a candidate");
        assert_eq!(
            candidate.relative_path,
            "history/2026-01-01/120000001_aaaaaaaa.txt"
        );
        assert_eq!(candidate.kind, crate::model::ClipKind::Text);
    }

    #[test]
    fn concurrent_write_and_delete_aborts_stale_batch_without_overwriting_or_resurrecting() {
        let (_dir, folder, config, cache) = setup();
        let deleted_outcome = write_text_history_clip(
            &folder,
            &config,
            "to be deleted",
            &WriteClipOptions::default(),
        )
        .expect("write to_be_deleted");
        let deleted_rel = match deleted_outcome {
            crate::clip::ClipWriteOutcome::Written(w) => w.relative_path,
            _ => panic!("expected written"),
        };
        {
            let mut guard = cache.lock().unwrap_or_else(PoisonError::into_inner);
            guard
                .reconcile(&folder, &config)
                .expect("initial reconcile");
        }

        // External file discovered during split scan.
        write_external_clip(
            &folder,
            "history/2026-01-01/120000001_bbbbbbbb.txt",
            "external clip",
        );

        let scan_entered = Arc::new(Barrier::new(2));
        let allow_commit = Arc::new(Barrier::new(2));

        let cache_bg = Arc::clone(&cache);
        let folder_bg = folder.clone();
        let config_bg = config.clone();
        let scan_entered_bg = Arc::clone(&scan_entered);
        let allow_commit_bg = Arc::clone(&allow_commit);

        let handle = std::thread::spawn(move || {
            reconcile_split_with_hooks(
                &cache_bg,
                &folder_bg,
                &config_bg,
                100,
                None,
                &|| {
                    scan_entered_bg.wait();
                    allow_commit_bg.wait();
                },
                &|_| {},
            )
            .expect("split reconcile")
        });

        scan_entered.wait();

        // While background reconcile is scanning unlocked, delete `deleted_rel` and write a new
        // clip via foreground synchronous reconcile (bumping `mutation_generation`).
        delete_clip(&folder, Path::new(&deleted_rel)).expect("delete clip");
        write_text_history_clip(
            &folder,
            &config,
            "fresh foreground clip",
            &WriteClipOptions::default(),
        )
        .expect("write fresh");
        {
            let mut guard = cache.lock().unwrap_or_else(PoisonError::into_inner);
            guard
                .reconcile(&folder, &config)
                .expect("foreground reconcile");
        }

        allow_commit.wait();
        let outcome = handle.join().expect("join");
        assert!(outcome.aborted_stale, "stale batch must abort");

        // Deleted clip must not be resurrected, and fresh clip must remain indexed.
        {
            let guard = cache.lock().unwrap_or_else(PoisonError::into_inner);
            assert!(
                guard
                    .search("to be deleted", SearchOptions::default())
                    .expect("search deleted")
                    .clips
                    .is_empty(),
                "deleted clip must not be resurrected"
            );
            assert_eq!(
                guard
                    .search("fresh foreground", SearchOptions::default())
                    .expect("search fresh")
                    .clips
                    .len(),
                1
            );
        }

        // A follow-up pass sees a clean state; another external drop is indexed cleanly.
        write_external_clip(
            &folder,
            "history/2026-01-01/120000002_cccccccc.txt",
            "followup external clip",
        );
        let followup = reconcile_split(&cache, &folder, &config, 100, None).expect("followup");
        assert!(!followup.aborted_stale);
        assert_eq!(followup.report.clips_added, 1);

        let guard = cache.lock().unwrap_or_else(PoisonError::into_inner);
        assert_eq!(
            guard
                .search("followup external clip", SearchOptions::default())
                .expect("search external")
                .clips
                .len(),
            1
        );
        assert!(guard
            .search("to be deleted", SearchOptions::default())
            .expect("search deleted after followup")
            .clips
            .is_empty());
    }
}
