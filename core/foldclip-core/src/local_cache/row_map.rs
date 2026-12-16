use crate::model::{ClipKind, ClipSummary, ClipZone, SnippetSummary};

pub(super) fn zone_to_db(zone: ClipZone) -> &'static str {
    match zone {
        ClipZone::History => "history",
        ClipZone::Pinned => "pinned",
    }
}

pub(super) fn kind_to_db(kind: ClipKind) -> &'static str {
    match kind {
        ClipKind::Text => "text",
        ClipKind::Image => "image",
        ClipKind::File => "file",
    }
}

fn db_to_zone(raw: &str) -> rusqlite::Result<ClipZone> {
    match raw {
        "history" => Ok(ClipZone::History),
        "pinned" => Ok(ClipZone::Pinned),
        other => Err(rusqlite::Error::FromSqlConversionFailure(
            1,
            rusqlite::types::Type::Text,
            format!("unknown clip zone '{other}'").into(),
        )),
    }
}

pub(super) fn db_to_kind(raw: &str) -> rusqlite::Result<ClipKind> {
    match raw {
        "text" => Ok(ClipKind::Text),
        "image" => Ok(ClipKind::Image),
        "file" => Ok(ClipKind::File),
        other => Err(rusqlite::Error::FromSqlConversionFailure(
            2,
            rusqlite::types::Type::Text,
            format!("unknown clip kind '{other}'").into(),
        )),
    }
}

pub(super) fn map_clip_summary(row: &rusqlite::Row<'_>) -> rusqlite::Result<ClipSummary> {
    let zone_raw: String = row.get(1)?;
    let kind_raw: String = row.get(2)?;
    let kind = db_to_kind(&kind_raw)?;
    let hash: String = row.get(3)?;
    let thumbnail_path = (kind == ClipKind::Image)
        .then(|| super::thumbnails::thumbnail_relative_path(&hash))
        .flatten();
    let byte_size_i64: i64 = row.get(6)?;
    let byte_size = u64::try_from(byte_size_i64).map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            6,
            rusqlite::types::Type::Integer,
            format!("negative clip byte_size: {byte_size_i64}").into(),
        )
    })?;
    let width_i64: Option<i64> = row.get(11)?;
    let height_i64: Option<i64> = row.get(12)?;
    let image_width = width_i64
        .map(|v| {
            u32::try_from(v).map_err(|_| {
                rusqlite::Error::FromSqlConversionFailure(
                    11,
                    rusqlite::types::Type::Integer,
                    format!("invalid image_width: {v}").into(),
                )
            })
        })
        .transpose()?;
    let image_height = height_i64
        .map(|v| {
            u32::try_from(v).map_err(|_| {
                rusqlite::Error::FromSqlConversionFailure(
                    12,
                    rusqlite::types::Type::Integer,
                    format!("invalid image_height: {v}").into(),
                )
            })
        })
        .transpose()?;

    let file_count_i64: Option<i64> = row.get(13)?;
    let file_count = file_count_i64
        .map(|v| {
            u32::try_from(v).map_err(|_| {
                rusqlite::Error::FromSqlConversionFailure(
                    13,
                    rusqlite::types::Type::Integer,
                    format!("invalid file_count: {v}").into(),
                )
            })
        })
        .transpose()?;
    let first_file_path: Option<String> = row.get(14)?;

    Ok(ClipSummary {
        id: row.get(0)?,
        zone: db_to_zone(&zone_raw)?,
        kind,
        hash,
        created_at_ms: row.get(4)?,
        preview_text: row.get(5)?,
        byte_size,
        relative_path: row.get(7)?,
        source_app: row.get(8)?,
        source_app_name: row.get(9)?,
        device: row.get(10)?,
        image_width,
        image_height,
        thumbnail_path,
        file_count,
        first_file_path,
    })
}

pub(super) fn map_snippet_summary(row: &rusqlite::Row<'_>) -> rusqlite::Result<SnippetSummary> {
    let enabled_i64: i64 = row.get(5)?;
    let has_conflict_i64: i64 = row.get(7)?;
    Ok(SnippetSummary {
        id: row.get(0)?,
        group_id: row.get(1)?,
        group_name: row.get(2)?,
        title: row.get(3)?,
        order: row.get(4)?,
        enabled: enabled_i64 != 0,
        relative_path: row.get(6)?,
        has_conflict: has_conflict_i64 != 0,
    })
}
