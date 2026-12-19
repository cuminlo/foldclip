use rusqlite::{params, types::Value as SqlValue};

use super::row_map::{map_clip_summary, map_snippet_summary, zone_to_db};
use super::schema::sqlite_err;
use super::{
    HistoryOverview, LocalCache, SearchOptions, SearchResults, SearchScope,
    MINIMUM_TRIGRAM_TERM_CHARS,
};
use crate::config::DisplayConfig;
use crate::error::FoldclipError;
use crate::model::{
    ClipSummary, ClipZone, FoldGroup, SnippetGroup, SnippetSummary, SyncFolderStats,
};
use crate::snippet::UNCATEGORIZED_GROUP_ID;

#[derive(Debug, Default)]
struct ParsedQuery<'a> {
    long_terms: Vec<&'a str>,
    short_terms: Vec<&'a str>,
}

impl<'a> ParsedQuery<'a> {
    fn parse(query: &'a str) -> Self {
        let mut parsed = Self::default();
        for term in query.split_whitespace() {
            if term.chars().count() >= MINIMUM_TRIGRAM_TERM_CHARS {
                parsed.long_terms.push(term);
            } else {
                parsed.short_terms.push(term);
            }
        }
        parsed
    }

    fn is_empty(&self) -> bool {
        self.long_terms.is_empty() && self.short_terms.is_empty()
    }
}

impl LocalCache {
    /// Returns the unsearched history overview: all `Pinned Clip` items, the top
    /// `default_visible_history` `History Clip` items, and collapsed `Fold Group` ranges.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidConfig`] if `display.fold_group_size == 0`, or
    /// [`FoldclipError::LocalCache`] if the SQLite query fails.
    pub fn query_history_overview(
        &self,
        display: &DisplayConfig,
    ) -> Result<HistoryOverview, FoldclipError> {
        if display.fold_group_size == 0 {
            return Err(FoldclipError::InvalidConfig(
                "display.fold_group_size must be at least 1".to_owned(),
            ));
        }

        let pinned = self.query_zone_clips(ClipZone::Pinned, None, 0)?;

        let total_history_i64: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM clips WHERE zone = 'history'",
                [],
                |row| row.get(0),
            )
            .map_err(sqlite_err)?;
        let total_history_count = usize::try_from(total_history_i64).unwrap_or(0);

        let visible_limit = usize::try_from(display.default_visible_history).unwrap_or(usize::MAX);
        let visible_history = if visible_limit == 0 {
            Vec::new()
        } else {
            self.query_zone_clips(ClipZone::History, Some(visible_limit), 0)?
        };

        let fold_size = usize::try_from(display.fold_group_size).unwrap_or(1);
        let remaining = total_history_count.saturating_sub(visible_history.len());
        let mut fold_groups = Vec::new();
        let mut offset = 0usize;
        let mut index = 0usize;
        while offset < remaining {
            let count = (remaining - offset).min(fold_size);
            let start_rank = visible_history.len() + offset + 1;
            let end_rank = start_rank + count - 1;
            fold_groups.push(FoldGroup {
                index,
                start_rank,
                end_rank,
                count,
            });
            offset += count;
            index += 1;
        }

        Ok(HistoryOverview {
            pinned,
            visible_history,
            fold_groups,
            total_history_count,
        })
    }

    /// Queries the `ClipSummary` items inside a specific collapsed `Fold Group` (`group_index`).
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidConfig`] if `display.fold_group_size == 0`, or
    /// [`FoldclipError::LocalCache`] if the SQLite query fails.
    pub fn query_fold_group_clips(
        &self,
        display: &DisplayConfig,
        group_index: usize,
    ) -> Result<Vec<ClipSummary>, FoldclipError> {
        if display.fold_group_size == 0 {
            return Err(FoldclipError::InvalidConfig(
                "display.fold_group_size must be at least 1".to_owned(),
            ));
        }

        let visible = usize::try_from(display.default_visible_history).unwrap_or(usize::MAX);
        let group_size = usize::try_from(display.fold_group_size).unwrap_or(1);
        let Some(group_offset) = group_index.checked_mul(group_size) else {
            return Ok(Vec::new());
        };
        let Some(offset) = visible.checked_add(group_offset) else {
            return Ok(Vec::new());
        };

        self.query_zone_clips(ClipZone::History, Some(group_size), offset)
    }

    /// Returns every `History Clip` summary, newest first (`created_at_ms DESC`,
    /// `relative_path ASC`), without pagination or `Fold Group` aggregation. `Pinned Clip` and
    /// `Snippet` entries are excluded; payloads stay lazily loaded.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::LocalCache`] if the SQLite query fails.
    pub fn all_history_clips(&self) -> Result<Vec<ClipSummary>, FoldclipError> {
        self.query_zone_clips(ClipZone::History, None, 0)
    }

    /// Searches indexed `Clip` and/or enabled `Snippet` summaries using hybrid FTS5 `trigram`
    /// (>= 3 character terms) and `LIKE` fallback (1–2 character CJK/Latin short terms).
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::LocalCache`] if the SQLite query fails.
    pub fn search(
        &self,
        query: &str,
        options: SearchOptions,
    ) -> Result<SearchResults, FoldclipError> {
        let parsed = ParsedQuery::parse(query);
        if parsed.is_empty() || options.limit == 0 {
            return Ok(SearchResults::default());
        }

        let mut results = SearchResults::default();
        if matches!(
            options.scope,
            SearchScope::ClipsOnly | SearchScope::ClipsAndSnippets
        ) {
            results.clips = self.search_clips(&parsed, options.limit)?;
        }
        if matches!(
            options.scope,
            SearchScope::SnippetsOnly | SearchScope::ClipsAndSnippets
        ) {
            results.snippets = self.search_snippets(&parsed, options.limit)?;
        }

        Ok(results)
    }

    /// Returns enabled `Snippet Group` entries with counts reflecting only enabled `Snippet`
    /// items, sorted in the same display order as [`crate::snippet::list_snippet_groups`].
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::LocalCache`] if the SQLite query fails.
    pub fn query_enabled_snippet_groups(&self) -> Result<Vec<SnippetGroup>, FoldclipError> {
        let mut stmt = self
            .conn
            .prepare(
                "
                SELECT g.id, g.name, g.dir_name, g.sort_order, g.enabled,
                       COALESCE(c.enabled_count, 0) AS snippet_count
                FROM snippet_groups g
                LEFT JOIN (
                    SELECT group_id, COUNT(*) AS enabled_count
                    FROM snippets
                    WHERE enabled = 1
                    GROUP BY group_id
                ) c ON c.group_id = g.id
                WHERE g.enabled = 1
                ",
            )
            .map_err(sqlite_err)?;

        let rows = stmt
            .query_map([], |row| {
                let enabled_i64: i64 = row.get(4)?;
                let count_i64: i64 = row.get(5)?;
                Ok(SnippetGroup {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    dir_name: row.get(2)?,
                    order: row.get(3)?,
                    enabled: enabled_i64 != 0,
                    snippet_count: usize::try_from(count_i64).unwrap_or(0),
                })
            })
            .map_err(sqlite_err)?;

        let mut groups = Vec::new();
        for row in rows {
            groups.push(row.map_err(sqlite_err)?);
        }
        groups.sort_by(|a, b| {
            (
                a.id == UNCATEGORIZED_GROUP_ID,
                a.order,
                a.name.to_lowercase(),
                &a.dir_name,
            )
                .cmp(&(
                    b.id == UNCATEGORIZED_GROUP_ID,
                    b.order,
                    b.name.to_lowercase(),
                    &b.dir_name,
                ))
        });
        Ok(groups)
    }

    /// Returns enabled `SnippetSummary` items belonging to enabled `Snippet Group` entries,
    /// sorted in the same display order as [`crate::snippet::list_snippets`].
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::LocalCache`] if the SQLite query fails.
    pub fn query_enabled_snippet_summaries(&self) -> Result<Vec<SnippetSummary>, FoldclipError> {
        let mut stmt = self
            .conn
            .prepare(
                "
                SELECT s.id, s.group_id, s.group_name, s.title, s.sort_order, s.enabled,
                       s.relative_path, s.has_conflict
                FROM snippets s
                INNER JOIN snippet_groups g ON g.id = s.group_id
                WHERE s.enabled = 1 AND g.enabled = 1
                ",
            )
            .map_err(sqlite_err)?;

        let rows = stmt
            .query_map([], map_snippet_summary)
            .map_err(sqlite_err)?;

        let mut snippets = Vec::new();
        for row in rows {
            snippets.push(row.map_err(sqlite_err)?);
        }
        sort_snippet_summaries(&mut snippets);
        Ok(snippets)
    }

    /// Returns every cached `SnippetSummary` (enabled and disabled, in enabled and disabled
    /// groups), sorted in the same display order as [`crate::snippet::list_snippets`].
    ///
    /// Bodies are never loaded; callers read one snippet lazily when editing or copying.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::LocalCache`] if the SQLite query fails.
    pub fn query_snippet_summaries(&self) -> Result<Vec<SnippetSummary>, FoldclipError> {
        let mut stmt = self
            .conn
            .prepare(
                "
                SELECT s.id, s.group_id, s.group_name, s.title, s.sort_order, s.enabled,
                       s.relative_path, s.has_conflict
                FROM snippets s
                ",
            )
            .map_err(sqlite_err)?;

        let rows = stmt
            .query_map([], map_snippet_summary)
            .map_err(sqlite_err)?;

        let mut snippets = Vec::new();
        for row in rows {
            snippets.push(row.map_err(sqlite_err)?);
        }
        sort_snippet_summaries(&mut snippets);
        Ok(snippets)
    }

    /// Returns aggregate counts and byte totals from `Local Cache`.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::LocalCache`] if SQLite queries fail.
    pub fn stats(&self) -> Result<SyncFolderStats, FoldclipError> {
        let history_count_i64: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM clips WHERE zone = 'history'",
                [],
                |row| row.get(0),
            )
            .map_err(sqlite_err)?;
        let pinned_count_i64: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM clips WHERE zone = 'pinned'",
                [],
                |row| row.get(0),
            )
            .map_err(sqlite_err)?;
        let snippet_group_count_i64: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM snippet_groups", [], |row| row.get(0))
            .map_err(sqlite_err)?;
        let snippet_count_i64: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM snippets", [], |row| row.get(0))
            .map_err(sqlite_err)?;
        let total_bytes_i64: i64 = self
            .conn
            .query_row(
                "SELECT COALESCE(SUM(byte_size), 0) FROM tracked_files",
                [],
                |row| row.get(0),
            )
            .map_err(sqlite_err)?;

        Ok(SyncFolderStats {
            history_count: usize::try_from(history_count_i64).unwrap_or(0),
            pinned_count: usize::try_from(pinned_count_i64).unwrap_or(0),
            snippet_group_count: usize::try_from(snippet_group_count_i64).unwrap_or(0),
            snippet_count: usize::try_from(snippet_count_i64).unwrap_or(0),
            total_bytes: u64::try_from(total_bytes_i64).unwrap_or(0),
        })
    }

    pub(super) fn latest_history_clip(&self) -> Result<Option<ClipSummary>, FoldclipError> {
        Ok(self
            .query_zone_clips(ClipZone::History, Some(1), 0)?
            .into_iter()
            .next())
    }

    fn query_zone_clips(
        &self,
        zone: ClipZone,
        limit: Option<usize>,
        offset: usize,
    ) -> Result<Vec<ClipSummary>, FoldclipError> {
        let zone_str = zone_to_db(zone);
        let limit_i64 = match limit {
            Some(v) => i64::try_from(v).unwrap_or(i64::MAX),
            None => -1,
        };
        let offset_i64 = i64::try_from(offset).unwrap_or(i64::MAX);

        let mut stmt = self
            .conn
            .prepare(
                "
                SELECT id, zone, kind, hash, created_at_ms, preview_text, byte_size,
                       relative_path, source_app, source_app_name, device,
                       image_width, image_height, file_count, first_file_path
                FROM clips
                WHERE zone = ?1
                ORDER BY created_at_ms DESC, relative_path ASC
                LIMIT ?2 OFFSET ?3
                ",
            )
            .map_err(sqlite_err)?;

        let rows = stmt
            .query_map(params![zone_str, limit_i64, offset_i64], map_clip_summary)
            .map_err(sqlite_err)?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(sqlite_err)?);
        }
        Ok(out)
    }

    fn search_clips(
        &self,
        query: &ParsedQuery<'_>,
        limit: usize,
    ) -> Result<Vec<ClipSummary>, FoldclipError> {
        let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);

        let mut sql = String::from(
            "SELECT c.id, c.zone, c.kind, c.hash, c.created_at_ms, c.preview_text, c.byte_size, \
             c.relative_path, c.source_app, c.source_app_name, c.device, \
             c.image_width, c.image_height, c.file_count, c.first_file_path \
             FROM clips c ",
        );

        let mut bind_values: Vec<SqlValue> = Vec::new();
        let has_fts = !query.long_terms.is_empty();
        if has_fts {
            bind_values.push(SqlValue::Text(build_fts_match_query(&query.long_terms)));
            sql.push_str(
                "JOIN clips_fts ON clips_fts.rowid = c.rowid \
                 WHERE clips_fts MATCH ? ",
            );
        } else {
            sql.push_str("WHERE 1 = 1 ");
        }

        append_like_any_column_filter(
            &mut sql,
            &mut bind_values,
            &query.short_terms,
            &[
                "c.indexed_text",
                "COALESCE(c.source_app_name, '')",
                "COALESCE(c.device, '')",
            ],
        );

        if has_fts {
            sql.push_str(
                "ORDER BY bm25(clips_fts) ASC, c.created_at_ms DESC, c.relative_path ASC LIMIT ?",
            );
        } else {
            sql.push_str(
                "ORDER BY CASE WHEN c.zone = 'pinned' THEN 0 ELSE 1 END ASC, \
                 c.created_at_ms DESC, c.relative_path ASC LIMIT ?",
            );
        }
        bind_values.push(SqlValue::Integer(limit_i64));

        let mut stmt = self.conn.prepare(&sql).map_err(sqlite_err)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(bind_values), map_clip_summary)
            .map_err(sqlite_err)?;

        let mut clips = Vec::new();
        for row in rows {
            clips.push(row.map_err(sqlite_err)?);
        }
        Ok(clips)
    }

    fn search_snippets(
        &self,
        query: &ParsedQuery<'_>,
        limit: usize,
    ) -> Result<Vec<SnippetSummary>, FoldclipError> {
        let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);

        let mut sql = String::from(
            "SELECT s.id, s.group_id, s.group_name, s.title, s.sort_order, s.enabled, \
             s.relative_path, s.has_conflict \
             FROM snippets s ",
        );

        let mut bind_values: Vec<SqlValue> = Vec::new();
        let has_fts = !query.long_terms.is_empty();
        if has_fts {
            bind_values.push(SqlValue::Text(build_fts_match_query(&query.long_terms)));
            sql.push_str(
                "JOIN snippets_fts ON snippets_fts.rowid = s.rowid \
                 WHERE snippets_fts MATCH ? AND s.enabled = 1 ",
            );
        } else {
            sql.push_str("WHERE s.enabled = 1 ");
        }

        append_like_any_column_filter(
            &mut sql,
            &mut bind_values,
            &query.short_terms,
            &["s.title", "s.indexed_body", "s.group_name"],
        );

        if has_fts {
            // Boost title (10.0) and group_name (2.0) over body (1.0).
            sql.push_str(
                "ORDER BY bm25(snippets_fts, 10.0, 1.0, 2.0) ASC, \
                 s.sort_order ASC, s.relative_path ASC LIMIT ?",
            );
        } else {
            sql.push_str("ORDER BY CASE WHEN (");
            for (idx, term) in query.short_terms.iter().enumerate() {
                if idx > 0 {
                    sql.push_str(" OR ");
                }
                sql.push_str("s.title LIKE ? ESCAPE '\\'");
                bind_values.push(SqlValue::Text(build_like_pattern(term)));
            }
            sql.push_str(") THEN 0 ELSE 1 END ASC, s.sort_order ASC, s.relative_path ASC LIMIT ?");
        }
        bind_values.push(SqlValue::Integer(limit_i64));

        let mut stmt = self.conn.prepare(&sql).map_err(sqlite_err)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(bind_values), map_snippet_summary)
            .map_err(sqlite_err)?;

        let mut snippets = Vec::new();
        for row in rows {
            snippets.push(row.map_err(sqlite_err)?);
        }
        Ok(snippets)
    }
}

fn sort_snippet_summaries(snippets: &mut [SnippetSummary]) {
    snippets.sort_by(|a, b| {
        (a.order, a.title.to_lowercase(), &a.relative_path).cmp(&(
            b.order,
            b.title.to_lowercase(),
            &b.relative_path,
        ))
    });
}

fn build_fts_match_query(terms: &[&str]) -> String {
    let mut query = String::new();
    for (idx, term) in terms.iter().enumerate() {
        if idx > 0 {
            query.push(' ');
        }
        query.push('"');
        for ch in term.chars() {
            if ch == '"' {
                query.push_str("\"\"");
            } else {
                query.push(ch);
            }
        }
        query.push('"');
    }
    query
}

fn build_like_pattern(term: &str) -> String {
    let mut pattern = String::with_capacity(term.len() + 2);
    pattern.push('%');
    for ch in term.chars() {
        match ch {
            '\\' | '%' | '_' => {
                pattern.push('\\');
                pattern.push(ch);
            }
            other => pattern.push(other),
        }
    }
    pattern.push('%');
    pattern
}

fn append_like_any_column_filter(
    sql: &mut String,
    bind_values: &mut Vec<SqlValue>,
    short_terms: &[&str],
    columns: &[&str],
) {
    use std::fmt::Write as _;

    for term in short_terms {
        let pattern = build_like_pattern(term);
        sql.push_str("AND (");
        for (idx, col) in columns.iter().enumerate() {
            if idx > 0 {
                sql.push_str(" OR ");
            }
            let _ = write!(sql, "{col} LIKE ? ESCAPE '\\'");
            bind_values.push(SqlValue::Text(pattern.clone()));
        }
        sql.push_str(") ");
    }
}
