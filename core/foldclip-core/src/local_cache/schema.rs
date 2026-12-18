use std::collections::HashMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use rusqlite::Connection;

use super::snapshot::{EntryKind, FileStat, TrackedEntry};
use super::{LocalCache, CURRENT_CACHE_SCHEMA, INDEX_DB_FILE_NAME};
use crate::error::FoldclipError;
use crate::sync_folder::SyncFolder;

impl LocalCache {
    /// Opens or initializes `<cache_dir>/index.db`, validating that `cache_dir` is strictly outside
    /// `sync_folder`.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidPath`] if `cache_dir` is empty, points to a non-directory
    /// file (including symlinks to non-directories or broken symlinks), or is equal to / nested
    /// inside `sync_folder`; [`FoldclipError::Io`] on directory creation failure; or
    /// [`FoldclipError::LocalCache`] on SQLite initialization failure.
    pub fn open(
        sync_folder: &SyncFolder,
        cache_dir: impl AsRef<Path>,
    ) -> Result<Self, FoldclipError> {
        let cache_path = cache_dir.as_ref();
        if cache_path.as_os_str().is_empty() {
            return Err(FoldclipError::InvalidPath(
                "local cache directory path cannot be empty".to_owned(),
            ));
        }
        match fs::symlink_metadata(cache_path) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    if !cache_path.is_dir() {
                        return Err(FoldclipError::InvalidPath(format!(
                            "local cache path is not a directory: {}",
                            cache_path.display()
                        )));
                    }
                } else if !meta.is_dir() {
                    return Err(FoldclipError::InvalidPath(format!(
                        "local cache path is not a directory: {}",
                        cache_path.display()
                    )));
                }
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(err) => return Err(FoldclipError::Io(err)),
        }

        let normalized_sync = normalize_path_for_containment(sync_folder.root())?;
        let normalized_cache = normalize_path_for_containment(cache_path)?;
        if normalized_cache == normalized_sync || normalized_cache.starts_with(&normalized_sync) {
            return Err(FoldclipError::InvalidPath(format!(
                "local cache directory must not be inside the sync folder: {} (sync folder: {})",
                cache_path.display(),
                sync_folder.root().display()
            )));
        }

        fs::create_dir_all(cache_path)?;
        let db_path = cache_path.join(INDEX_DB_FILE_NAME);
        let conn = Connection::open(&db_path).map_err(sqlite_err)?;

        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA foreign_keys = ON;
            PRAGMA temp_store = MEMORY;
            PRAGMA busy_timeout = 5000;
            ",
        )
        .map_err(sqlite_err)?;

        let mut cache = Self {
            conn,
            cache_dir: cache_path.to_path_buf(),
            db_path,
            thumbnails: super::thumbnails::ThumbnailQueue::start()?,
            thumbnails_backfilled: false,
            mutation_generation: 0,
            skipped_snippets: HashMap::new(),
        };
        cache.ensure_schema()?;
        Ok(cache)
    }

    /// Returns the `Local Cache` directory path.
    #[must_use]
    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    /// Returns the path to `index.db` inside [`LocalCache::cache_dir`].
    #[must_use]
    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    /// Releases idle memory held by SQLite and cached prepared statements.
    ///
    /// Runs `PRAGMA shrink_memory` and flushes rusqlite's prepared statement cache. Client
    /// integrations call this after being inactive for more than 15 seconds or on
    /// `onTrimMemory` to stay within the process memory budget.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::LocalCache`] if SQLite rejects the pragma.
    pub fn trim_memory(&self) -> Result<(), FoldclipError> {
        self.conn
            .execute_batch("PRAGMA shrink_memory;")
            .map_err(sqlite_err)?;
        self.conn.flush_prepared_statement_cache();
        Ok(())
    }

    fn ensure_schema(&mut self) -> Result<(), FoldclipError> {
        let version: i32 = self
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(sqlite_err)?;
        if version == CURRENT_CACHE_SCHEMA {
            return Ok(());
        }

        let tx = self.conn.transaction().map_err(sqlite_err)?;
        tx.execute_batch(
            "
            DROP TABLE IF EXISTS clip_file_paths;
            DROP TABLE IF EXISTS clips_fts;
            DROP TABLE IF EXISTS snippets_fts;
            DROP TABLE IF EXISTS clips;
            DROP TABLE IF EXISTS snippets;
            DROP TABLE IF EXISTS snippet_groups;
            DROP TABLE IF EXISTS tracked_files;

            CREATE TABLE tracked_files (
                relative_path TEXT PRIMARY KEY,
                entry_kind TEXT NOT NULL,
                byte_size INTEGER NOT NULL,
                mtime_sec INTEGER NOT NULL,
                mtime_nanos INTEGER NOT NULL
            );

            CREATE TABLE clips (
                id TEXT PRIMARY KEY,
                zone TEXT NOT NULL,
                kind TEXT NOT NULL,
                hash TEXT NOT NULL,
                created_at_ms INTEGER NOT NULL,
                preview_text TEXT NOT NULL,
                byte_size INTEGER NOT NULL,
                relative_path TEXT NOT NULL UNIQUE,
                sidecar_relative_path TEXT,
                source_app TEXT,
                source_app_name TEXT,
                device TEXT,
                image_width INTEGER,
                image_height INTEGER,
                indexed_text TEXT NOT NULL,
                is_local_only INTEGER NOT NULL DEFAULT 0,
                file_count INTEGER,
                first_file_path TEXT
            );

            CREATE TABLE clip_file_paths (
                clip_id TEXT NOT NULL,
                position INTEGER NOT NULL,
                file_path TEXT NOT NULL,
                PRIMARY KEY (clip_id, position),
                FOREIGN KEY (clip_id) REFERENCES clips(id) ON DELETE CASCADE
            );

            CREATE INDEX idx_clips_zone_created
                ON clips(zone, created_at_ms DESC, relative_path ASC);

            CREATE VIRTUAL TABLE clips_fts USING fts5(
                indexed_text,
                source_app_name,
                device,
                content='clips',
                content_rowid='rowid',
                tokenize = 'trigram'
            );

            CREATE TABLE snippet_groups (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                dir_name TEXT NOT NULL,
                sort_order INTEGER NOT NULL,
                enabled INTEGER NOT NULL,
                snippet_count INTEGER NOT NULL
            );

            CREATE TABLE snippets (
                id TEXT PRIMARY KEY,
                group_id TEXT NOT NULL,
                group_name TEXT NOT NULL,
                title TEXT NOT NULL,
                sort_order INTEGER NOT NULL,
                enabled INTEGER NOT NULL,
                relative_path TEXT NOT NULL UNIQUE,
                has_conflict INTEGER NOT NULL,
                indexed_body TEXT NOT NULL
            );

            CREATE INDEX idx_snippets_enabled_order
                ON snippets(enabled, sort_order ASC, relative_path ASC);

            CREATE VIRTUAL TABLE snippets_fts USING fts5(
                title,
                indexed_body,
                group_name,
                content='snippets',
                content_rowid='rowid',
                tokenize = 'trigram'
            );
            ",
        )
        .map_err(sqlite_err)?;
        tx.pragma_update(None, "user_version", CURRENT_CACHE_SCHEMA)
            .map_err(sqlite_err)?;
        tx.commit().map_err(sqlite_err)?;
        Ok(())
    }

    pub(super) fn load_tracked_entries(
        &self,
    ) -> Result<HashMap<String, TrackedEntry>, FoldclipError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT relative_path, entry_kind, byte_size, mtime_sec, mtime_nanos FROM tracked_files",
            )
            .map_err(sqlite_err)?;
        let rows = stmt
            .query_map([], |row| {
                let rel_path: String = row.get(0)?;
                let entry_kind_raw: String = row.get(1)?;
                let entry_kind = EntryKind::from_db_str(&entry_kind_raw)?;
                let byte_size_i64: i64 = row.get(2)?;
                let byte_size = u64::try_from(byte_size_i64).map_err(|_| {
                    rusqlite::Error::FromSqlConversionFailure(
                        2,
                        rusqlite::types::Type::Integer,
                        format!("negative tracked byte_size: {byte_size_i64}").into(),
                    )
                })?;
                let mtime_sec: i64 = row.get(3)?;
                let mtime_nanos: i64 = row.get(4)?;
                Ok((
                    rel_path,
                    TrackedEntry {
                        entry_kind,
                        stat: FileStat {
                            byte_size,
                            mtime_sec,
                            mtime_nanos,
                        },
                    },
                ))
            })
            .map_err(sqlite_err)?;

        let mut map = HashMap::new();
        for row in rows {
            let (path, entry) = row.map_err(sqlite_err)?;
            map.insert(path, entry);
        }
        Ok(map)
    }
}

pub(super) fn sqlite_err(err: rusqlite::Error) -> FoldclipError {
    FoldclipError::LocalCache(err.to_string())
}

fn normalize_path_for_containment(path: &Path) -> Result<PathBuf, FoldclipError> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };

    let mut existing = abs.as_path();
    let mut suffix_components = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name() else {
            break;
        };
        suffix_components.push(name.to_os_string());
        let Some(parent) = existing.parent() else {
            break;
        };
        existing = parent;
    }

    let mut base = if existing.exists() {
        fs::canonicalize(existing)?
    } else {
        PathBuf::new()
    };

    for comp in suffix_components.into_iter().rev() {
        let comp_path = Path::new(&comp);
        if comp == "." {
            continue;
        }
        if comp == ".." {
            base.pop();
            continue;
        }
        base.push(comp_path);
    }

    // Resolve any remaining lexical `.` / `..` in case no ancestor existed on disk.
    if !existing.exists() {
        let mut normalized = PathBuf::new();
        for component in base.components() {
            match component {
                Component::CurDir => {}
                Component::ParentDir => {
                    normalized.pop();
                }
                Component::RootDir | Component::Prefix(_) | Component::Normal(_) => {
                    normalized.push(component.as_os_str());
                }
            }
        }
        return Ok(normalized);
    }

    Ok(base)
}
