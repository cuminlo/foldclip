use std::collections::HashMap;

use rusqlite::{params, OptionalExtension, Transaction};

use super::reconcile::SnippetIndexEntry;
use super::row_map::{db_to_kind, kind_to_db, zone_to_db};
use super::schema::sqlite_err;
use super::snapshot::TrackedEntry;
use crate::clip_scan::IndexedClipData;
use crate::error::FoldclipError;
use crate::model::{ClipKind, SnippetGroup};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RemovedClip {
    pub(super) kind: ClipKind,
    pub(super) hash: String,
}

struct ExistingClipRow {
    rowid: i64,
    indexed_text: String,
    kind: String,
    hash: String,
    source_app_name: Option<String>,
    device: Option<String>,
}

pub(super) fn delete_clip_row(
    tx: &Transaction<'_>,
    rel_path: &str,
) -> Result<Option<RemovedClip>, FoldclipError> {
    let existing = tx
        .query_row(
            "SELECT rowid, indexed_text, kind, hash, source_app_name, device \
             FROM clips WHERE relative_path = ?1",
            params![rel_path],
            |row| {
                Ok(ExistingClipRow {
                    rowid: row.get(0)?,
                    indexed_text: row.get(1)?,
                    kind: row.get(2)?,
                    hash: row.get(3)?,
                    source_app_name: row.get(4)?,
                    device: row.get(5)?,
                })
            },
        )
        .optional()
        .map_err(sqlite_err)?;

    let Some(existing) = existing else {
        return Ok(None);
    };
    tx.execute(
        "INSERT INTO clips_fts(clips_fts, rowid, indexed_text, source_app_name, device) \
         VALUES ('delete', ?1, ?2, ?3, ?4)",
        params![
            existing.rowid,
            existing.indexed_text,
            existing.source_app_name,
            existing.device
        ],
    )
    .map_err(sqlite_err)?;
    tx.execute(
        "DELETE FROM clips WHERE rowid = ?1",
        params![existing.rowid],
    )
    .map_err(sqlite_err)?;
    let kind = db_to_kind(&existing.kind).map_err(sqlite_err)?;
    Ok(Some(RemovedClip {
        kind,
        hash: existing.hash,
    }))
}

pub(super) fn upsert_clip_row(
    tx: &Transaction<'_>,
    item: &IndexedClipData,
) -> Result<Option<RemovedClip>, FoldclipError> {
    let parsed = &item.parsed;
    let removed = delete_clip_row(tx, &parsed.relative_path)?;

    let zone_str = zone_to_db(parsed.zone);
    let kind_str = kind_to_db(parsed.kind);
    let byte_size_i64 = i64::try_from(parsed.byte_size).unwrap_or(i64::MAX);
    let width_i64 = parsed.image_width.map(i64::from);
    let height_i64 = parsed.image_height.map(i64::from);

    tx.execute(
        "
        INSERT INTO clips (
            id, zone, kind, hash, created_at_ms, preview_text, byte_size,
            relative_path, sidecar_relative_path, source_app, source_app_name,
            device, image_width, image_height, indexed_text
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
        ",
        params![
            parsed.relative_path,
            zone_str,
            kind_str,
            parsed.hash,
            parsed.created_at_ms,
            parsed.preview_text,
            byte_size_i64,
            parsed.relative_path,
            parsed.sidecar_relative_path,
            parsed.source_app,
            parsed.source_app_name,
            parsed.device,
            width_i64,
            height_i64,
            item.indexed_text,
        ],
    )
    .map_err(sqlite_err)?;

    let rowid = tx.last_insert_rowid();
    tx.execute(
        "INSERT INTO clips_fts (rowid, indexed_text, source_app_name, device) \
         VALUES (?1, ?2, ?3, ?4)",
        params![
            rowid,
            item.indexed_text,
            parsed.source_app_name,
            parsed.device,
        ],
    )
    .map_err(sqlite_err)?;

    Ok(removed)
}

pub(super) fn apply_snippet_group_changes(
    tx: &Transaction<'_>,
    groups: &[SnippetGroup],
) -> Result<(), FoldclipError> {
    tx.execute("DELETE FROM snippet_groups", [])
        .map_err(sqlite_err)?;
    let mut stmt = tx
        .prepare(
            "
            INSERT INTO snippet_groups (id, name, dir_name, sort_order, enabled, snippet_count)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ",
        )
        .map_err(sqlite_err)?;
    for group in groups {
        let count_i64 = i64::try_from(group.snippet_count).unwrap_or(i64::MAX);
        stmt.execute(params![
            group.id,
            group.name,
            group.dir_name,
            group.order,
            i64::from(group.enabled),
            count_i64,
        ])
        .map_err(sqlite_err)?;
    }
    Ok(())
}

pub(super) fn replace_all_snippets(
    tx: &Transaction<'_>,
    snippets: &[SnippetIndexEntry],
) -> Result<(), FoldclipError> {
    tx.execute("DELETE FROM snippets", []).map_err(sqlite_err)?;
    let mut ins_snippet = tx
        .prepare(
            "
            INSERT INTO snippets (
                id, group_id, group_name, title, sort_order, enabled,
                relative_path, has_conflict, indexed_body
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
            ",
        )
        .map_err(sqlite_err)?;

    for item in snippets {
        let s = &item.summary;
        ins_snippet
            .execute(params![
                s.id,
                s.group_id,
                s.group_name,
                s.title,
                s.order,
                i64::from(s.enabled),
                s.relative_path,
                i64::from(s.has_conflict),
                item.indexed_body,
            ])
            .map_err(sqlite_err)?;
    }
    drop(ins_snippet);

    tx.execute(
        "INSERT INTO snippets_fts(snippets_fts) VALUES('rebuild')",
        [],
    )
    .map_err(sqlite_err)?;
    Ok(())
}

pub(super) fn apply_snippet_changes(
    tx: &Transaction<'_>,
    removed_paths: &[String],
    upserted: &[SnippetIndexEntry],
) -> Result<(), FoldclipError> {
    for rel in removed_paths {
        delete_snippet_row(tx, rel)?;
    }
    for item in upserted {
        upsert_snippet_row(tx, item)?;
    }
    Ok(())
}

fn delete_snippet_row(tx: &Transaction<'_>, rel_path: &str) -> Result<(), FoldclipError> {
    let existing: Option<(i64, String, String, String)> = tx
        .query_row(
            "SELECT rowid, title, indexed_body, group_name FROM snippets WHERE relative_path = ?1",
            params![rel_path],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()
        .map_err(sqlite_err)?;

    if let Some((rowid, title, indexed_body, group_name)) = existing {
        tx.execute(
            "INSERT INTO snippets_fts(snippets_fts, rowid, title, indexed_body, group_name) \
             VALUES ('delete', ?1, ?2, ?3, ?4)",
            params![rowid, title, indexed_body, group_name],
        )
        .map_err(sqlite_err)?;
        tx.execute("DELETE FROM snippets WHERE rowid = ?1", params![rowid])
            .map_err(sqlite_err)?;
    }

    Ok(())
}

fn upsert_snippet_row(tx: &Transaction<'_>, item: &SnippetIndexEntry) -> Result<(), FoldclipError> {
    let s = &item.summary;
    delete_snippet_row(tx, &s.relative_path)?;

    tx.execute(
        "
        INSERT INTO snippets (
            id, group_id, group_name, title, sort_order, enabled,
            relative_path, has_conflict, indexed_body
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
        ",
        params![
            s.id,
            s.group_id,
            s.group_name,
            s.title,
            s.order,
            i64::from(s.enabled),
            s.relative_path,
            i64::from(s.has_conflict),
            item.indexed_body,
        ],
    )
    .map_err(sqlite_err)?;

    let rowid = tx.last_insert_rowid();
    tx.execute(
        "INSERT INTO snippets_fts (rowid, title, indexed_body, group_name) \
         VALUES (?1, ?2, ?3, ?4)",
        params![rowid, s.title, item.indexed_body, s.group_name],
    )
    .map_err(sqlite_err)?;

    Ok(())
}

pub(super) fn sync_tracked_files(
    tx: &Transaction<'_>,
    old_tracked: &HashMap<String, TrackedEntry>,
    next_tracked: &HashMap<String, TrackedEntry>,
) -> Result<(), FoldclipError> {
    let mut del_stmt = tx
        .prepare("DELETE FROM tracked_files WHERE relative_path = ?1")
        .map_err(sqlite_err)?;
    for path in old_tracked.keys() {
        if !next_tracked.contains_key(path) {
            del_stmt.execute(params![path]).map_err(sqlite_err)?;
        }
    }

    let mut upsert_stmt = tx
        .prepare(
            "
            INSERT INTO tracked_files (relative_path, entry_kind, byte_size, mtime_sec, mtime_nanos)
            VALUES (?1, ?2, ?3, ?4, ?5)
            ON CONFLICT(relative_path) DO UPDATE SET
                entry_kind = excluded.entry_kind,
                byte_size = excluded.byte_size,
                mtime_sec = excluded.mtime_sec,
                mtime_nanos = excluded.mtime_nanos
            ",
        )
        .map_err(sqlite_err)?;

    for (path, entry) in next_tracked {
        if old_tracked.get(path) == Some(entry) {
            continue;
        }
        let byte_size_i64 = i64::try_from(entry.stat.byte_size).unwrap_or(i64::MAX);
        upsert_stmt
            .execute(params![
                path,
                entry.entry_kind.as_db_str(),
                byte_size_i64,
                entry.stat.mtime_sec,
                entry.stat.mtime_nanos
            ])
            .map_err(sqlite_err)?;
    }

    Ok(())
}

pub(super) fn apply_tracked_file_delta(
    tx: &Transaction<'_>,
    removed_paths: &[String],
    upserted: &[(String, TrackedEntry)],
) -> Result<(), FoldclipError> {
    if !removed_paths.is_empty() {
        let mut del_stmt = tx
            .prepare("DELETE FROM tracked_files WHERE relative_path = ?1")
            .map_err(sqlite_err)?;
        for path in removed_paths {
            del_stmt.execute(params![path]).map_err(sqlite_err)?;
        }
    }

    if !upserted.is_empty() {
        let mut upsert_stmt = tx
            .prepare(
                "
                INSERT INTO tracked_files (relative_path, entry_kind, byte_size, mtime_sec, mtime_nanos)
                VALUES (?1, ?2, ?3, ?4, ?5)
                ON CONFLICT(relative_path) DO UPDATE SET
                    entry_kind = excluded.entry_kind,
                    byte_size = excluded.byte_size,
                    mtime_sec = excluded.mtime_sec,
                    mtime_nanos = excluded.mtime_nanos
                ",
            )
            .map_err(sqlite_err)?;
        for (path, entry) in upserted {
            let byte_size_i64 = i64::try_from(entry.stat.byte_size).unwrap_or(i64::MAX);
            upsert_stmt
                .execute(params![
                    path,
                    entry.entry_kind.as_db_str(),
                    byte_size_i64,
                    entry.stat.mtime_sec,
                    entry.stat.mtime_nanos
                ])
                .map_err(sqlite_err)?;
        }
    }

    Ok(())
}
