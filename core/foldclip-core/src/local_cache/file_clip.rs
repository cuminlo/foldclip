//! Local-only `File Clip` storage inside `Local Cache` (`index.db`).
//!
//! `File Clip` entries store ordered local file paths without copying file bytes and are strictly
//! isolated from `Sync Folder` and `tracked_files`.

use std::collections::HashSet;
use std::path::Path;

use rusqlite::{params, OptionalExtension};

use super::row_map::{kind_to_db, zone_to_db};
use super::schema::sqlite_err;
use super::store::delete_clip_row;
use super::{LocalCache, LARGE_TEXT_INDEX_THRESHOLD_BYTES, MAX_LARGE_TEXT_INDEX_BYTES};
use crate::clip::{
    current_utc_millis, format_utc_date_and_time, non_empty_trimmed, MovedClip, PromoteClipOutcome,
    PromoteSkipReason, SidecarOption, WriteClipOptions, WrittenClip,
};
use crate::clip_scan::append_bounded_utf8;
use crate::error::FoldclipError;
use crate::model::{ClipKind, ClipZone};

/// Relative path prefix in `Local Cache` reserving a non-overlapping namespace for local-only
/// `File Clip` entries.
pub const LOCAL_FILE_CLIP_PREFIX: &str = "local/file/";

const FILE_CLIP_HASH_DOMAIN: &[u8] = b"foldclip:file-clip:v1\0";

/// Returns `true` if `relative_path` belongs to the local-only `File Clip` namespace.
#[must_use]
pub fn is_local_file_clip_path(relative_path: &str) -> bool {
    relative_path.starts_with(LOCAL_FILE_CLIP_PREFIX)
}

impl LocalCache {
    /// Persists an ordered list of local file paths as a local-only `File Clip` in `index.db`.
    ///
    /// Deduplicates by the domain-separated BLAKE3 digest of the normalized ordered path list:
    /// when an identical ordered list already exists in `Local Cache`, its timestamp and metadata
    /// are updated and it moves to the top of history while `replaced_paths` reports the replaced
    /// entry's `relative_path`. Never writes to `Sync Folder` or `tracked_files`.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidInput`] if `paths` is empty after validation or contains
    /// NUL bytes/blank items, [`FoldclipError::InvalidTimestamp`] if `options.created_at_ms` is
    /// out of range, or [`FoldclipError::LocalCache`] on SQLite failures.
    pub fn write_file_clip(
        &mut self,
        paths: &[String],
        options: &WriteClipOptions,
    ) -> Result<WrittenClip, FoldclipError> {
        let normalized = normalize_file_clip_paths(paths)?;
        let created_at_ms = match options.created_at_ms {
            Some(ts) => {
                let _ = format_utc_date_and_time(ts)?;
                ts
            }
            None => current_utc_millis()?,
        };

        let hash = hash_file_clip_paths(&normalized);
        let relative_path = format!("{LOCAL_FILE_CLIP_PREFIX}{hash}");
        let preview_text = build_file_clip_preview(&normalized);
        let indexed_text = build_file_clip_indexed_text(&normalized);
        let (source_app, source_app_name, device) = extract_origin(&options.sidecar);
        let file_count_i64 = i64::try_from(normalized.len()).unwrap_or(i64::MAX);
        let first_file_path = normalized.first().cloned();

        let tx = self.conn.transaction().map_err(sqlite_err)?;
        let replaced = delete_clip_row(&tx, &relative_path)?;
        let replaced_paths = if replaced.is_some() {
            vec![relative_path.clone()]
        } else {
            Vec::new()
        };

        tx.execute(
            "
            INSERT INTO clips (
                id, zone, kind, hash, created_at_ms, preview_text, byte_size,
                relative_path, sidecar_relative_path, source_app, source_app_name,
                device, image_width, image_height, indexed_text,
                is_local_only, file_count, first_file_path
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, 0,
                ?7, NULL, ?8, ?9,
                ?10, NULL, NULL, ?11,
                1, ?12, ?13
            )
            ",
            params![
                relative_path,
                zone_to_db(ClipZone::History),
                kind_to_db(ClipKind::File),
                hash,
                created_at_ms,
                preview_text,
                relative_path,
                source_app,
                source_app_name,
                device,
                indexed_text,
                file_count_i64,
                first_file_path,
            ],
        )
        .map_err(sqlite_err)?;

        let rowid = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO clips_fts (rowid, indexed_text, source_app_name, device) \
             VALUES (?1, ?2, ?3, ?4)",
            params![rowid, indexed_text, source_app_name, device],
        )
        .map_err(sqlite_err)?;

        {
            let mut path_stmt = tx
                .prepare(
                    "INSERT INTO clip_file_paths (clip_id, position, file_path) \
                     VALUES (?1, ?2, ?3)",
                )
                .map_err(sqlite_err)?;
            for (index, path) in normalized.iter().enumerate() {
                let position_i64 = i64::try_from(index).unwrap_or(i64::MAX);
                path_stmt
                    .execute(params![relative_path, position_i64, path])
                    .map_err(sqlite_err)?;
            }
        }

        tx.commit().map_err(sqlite_err)?;
        self.bump_mutation_generation();

        Ok(WrittenClip {
            relative_path,
            sidecar_relative_path: None,
            kind: ClipKind::File,
            hash,
            created_at_ms,
            byte_size: 0,
            image_width: None,
            image_height: None,
            replaced_paths,
        })
    }

    /// Loads the ordered list of local file paths for a `File Clip` on demand.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidPath`] if `relative_path` is not a local `File Clip`
    /// key, [`FoldclipError::NotFound`] if no paths exist for `relative_path`, or
    /// [`FoldclipError::LocalCache`] on SQLite failures.
    pub fn load_file_clip_paths(&self, relative_path: &str) -> Result<Vec<String>, FoldclipError> {
        validate_local_file_clip_key(relative_path)?;
        let mut stmt = self
            .conn
            .prepare(
                "SELECT file_path FROM clip_file_paths \
                 WHERE clip_id = ?1 ORDER BY position ASC",
            )
            .map_err(sqlite_err)?;
        let rows = stmt
            .query_map(params![relative_path], |row| row.get::<_, String>(0))
            .map_err(sqlite_err)?;
        let mut paths = Vec::new();
        for row in rows {
            paths.push(row.map_err(sqlite_err)?);
        }
        if paths.is_empty() {
            return Err(FoldclipError::NotFound(format!(
                "file clip {relative_path}"
            )));
        }
        Ok(paths)
    }

    /// Explicitly deletes a local-only `File Clip` from `Local Cache` and `clips_fts`.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidPath`] if `relative_path` is not a local `File Clip`
    /// key, [`FoldclipError::NotFound`] if the entry does not exist, or
    /// [`FoldclipError::LocalCache`] on SQLite failures.
    pub fn delete_local_file_clip(&mut self, relative_path: &str) -> Result<(), FoldclipError> {
        validate_local_file_clip_key(relative_path)?;
        let tx = self.conn.transaction().map_err(sqlite_err)?;
        let removed = delete_clip_row(&tx, relative_path)?;
        if removed.is_none() {
            return Err(FoldclipError::NotFound(format!(
                "file clip {relative_path}"
            )));
        }
        tx.commit().map_err(sqlite_err)?;
        self.bump_mutation_generation();
        Ok(())
    }

    /// Promotes a local-only `File Clip` to `target_created_at_ms` inside `Local Cache`.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidPath`] if `relative_path` is not a local `File Clip`
    /// key, [`FoldclipError::InvalidTimestamp`] if `target_created_at_ms` is out of range,
    /// [`FoldclipError::NotFound`] if the entry does not exist, or [`FoldclipError::LocalCache`]
    /// on SQLite failures.
    pub fn promote_local_file_clip(
        &mut self,
        relative_path: &str,
        target_created_at_ms: i64,
    ) -> Result<PromoteClipOutcome, FoldclipError> {
        validate_local_file_clip_key(relative_path)?;
        let _ = format_utc_date_and_time(target_created_at_ms)?;

        let tx = self.conn.transaction().map_err(sqlite_err)?;
        let existing: Option<(String, i64)> = tx
            .query_row(
                "SELECT hash, created_at_ms FROM clips \
                 WHERE relative_path = ?1 AND is_local_only = 1 AND kind = 'file'",
                params![relative_path],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(sqlite_err)?;

        let Some((hash, current_created_at_ms)) = existing else {
            return Err(FoldclipError::NotFound(format!(
                "file clip {relative_path}"
            )));
        };

        if current_created_at_ms == target_created_at_ms {
            return Ok(PromoteClipOutcome::Skipped {
                relative_path: relative_path.to_owned(),
                reason: PromoteSkipReason::AlreadyCurrent,
            });
        }

        tx.execute(
            "UPDATE clips SET created_at_ms = ?1 \
             WHERE relative_path = ?2 AND is_local_only = 1",
            params![target_created_at_ms, relative_path],
        )
        .map_err(sqlite_err)?;
        tx.commit().map_err(sqlite_err)?;
        self.bump_mutation_generation();

        Ok(PromoteClipOutcome::Promoted(MovedClip {
            from_relative_path: relative_path.to_owned(),
            to_relative_path: relative_path.to_owned(),
            from_sidecar_relative_path: None,
            to_sidecar_relative_path: None,
            zone: ClipZone::History,
            kind: ClipKind::File,
            hash,
            created_at_ms: target_created_at_ms,
            byte_size: 0,
        }))
    }
}

fn validate_local_file_clip_key(relative_path: &str) -> Result<(), FoldclipError> {
    if !is_local_file_clip_path(relative_path)
        || relative_path.len() <= LOCAL_FILE_CLIP_PREFIX.len()
    {
        return Err(FoldclipError::InvalidPath(format!(
            "invalid local file clip path: {relative_path}"
        )));
    }
    Ok(())
}

fn normalize_file_clip_paths(paths: &[String]) -> Result<Vec<String>, FoldclipError> {
    if paths.is_empty() {
        return Err(FoldclipError::InvalidInput(
            "file clip path list cannot be empty".to_owned(),
        ));
    }

    let mut normalized = Vec::with_capacity(paths.len());
    let mut seen = HashSet::with_capacity(paths.len());

    for raw in paths {
        if raw.contains('\0') {
            return Err(FoldclipError::InvalidInput(
                "file clip path cannot contain NUL bytes".to_owned(),
            ));
        }
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(FoldclipError::InvalidInput(
                "file clip path cannot be blank".to_owned(),
            ));
        }
        let cleaned = strip_trailing_slashes(trimmed);
        if seen.insert(cleaned.to_owned()) {
            normalized.push(cleaned.to_owned());
        }
    }

    if normalized.is_empty() {
        return Err(FoldclipError::InvalidInput(
            "file clip path list cannot be empty".to_owned(),
        ));
    }
    Ok(normalized)
}

fn strip_trailing_slashes(path: &str) -> &str {
    if path == "/" {
        return "/";
    }
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        "/"
    } else {
        trimmed
    }
}

fn hash_file_clip_paths(paths: &[String]) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(FILE_CLIP_HASH_DOMAIN);
    for path in paths {
        hasher.update(path.as_bytes());
        hasher.update(b"\0");
    }
    hasher.finalize().to_hex().to_string()
}

fn file_display_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .map_or_else(|| path.to_owned(), str::to_owned)
}

fn build_file_clip_preview(paths: &[String]) -> String {
    let first_name = paths
        .first()
        .map_or_else(String::new, |path| file_display_name(path));
    if paths.len() <= 1 {
        first_name
    } else {
        format!("{first_name} 等 {} 个文件", paths.len())
    }
}

fn build_file_clip_indexed_text(paths: &[String]) -> String {
    let mut full = String::new();
    for (idx, path) in paths.iter().enumerate() {
        if idx > 0 {
            full.push('\n');
        }
        let name = file_display_name(path);
        if name != *path {
            full.push_str(&name);
            full.push('\n');
        }
        full.push_str(path);
    }
    if u64::try_from(full.len()).is_ok_and(|len| len <= LARGE_TEXT_INDEX_THRESHOLD_BYTES) {
        return full;
    }
    let mut bounded = String::with_capacity(MAX_LARGE_TEXT_INDEX_BYTES);
    let _ = append_bounded_utf8(&mut bounded, &full, MAX_LARGE_TEXT_INDEX_BYTES);
    bounded
}

fn extract_origin(sidecar: &SidecarOption) -> (Option<String>, Option<String>, Option<String>) {
    match sidecar {
        SidecarOption::Disabled => (None, None, None),
        SidecarOption::Enabled(origin) => (
            non_empty_trimmed(origin.source_app.as_deref()),
            non_empty_trimmed(origin.source_app_name.as_deref()),
            non_empty_trimmed(origin.device.as_deref()),
        ),
    }
}
