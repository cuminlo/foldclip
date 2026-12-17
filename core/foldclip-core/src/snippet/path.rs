use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use super::format::{is_supported_snippet_extension, parse_order_prefix};
use super::{
    SnippetGroupMetadata, CURRENT_FOLDER_META_SCHEMA, FOLDER_META_FILE_NAME,
    PLACEHOLDER_SNIPPET_TITLE, UNCATEGORIZED_GROUP_ID,
};
use crate::error::FoldclipError;
use crate::model::ClipKind;
use crate::sync_folder::{should_ignore_path, SNIPPETS_DIR_NAME};

/// Maximum UTF-8 `Snippet` file size read into memory (10 MiB, matching the text clip cap).
pub(super) const SNIPPET_READ_LIMIT_BYTES: u64 = 10 * 1024 * 1024;
pub(super) const DEFAULT_GROUP_FALLBACK_DIR: &str = "group";
pub(super) const DEFAULT_SNIPPET_FALLBACK_STEM: &str = "snippet";

pub(super) fn read_bounded_utf8_file(
    path: &Path,
    relative_path_posix: &str,
    max_bytes: u64,
    kind: ClipKind,
) -> Result<String, FoldclipError> {
    let file = File::open(path)?;
    let byte_size = file.metadata()?.len();
    if byte_size > max_bytes {
        return Err(FoldclipError::PayloadTooLarge {
            kind,
            byte_size,
            max_bytes,
        });
    }
    let mut content = String::new();
    let bytes_read = file
        .take(max_bytes + 1)
        .read_to_string(&mut content)
        .map_err(|err| {
            if err.kind() == io::ErrorKind::InvalidData {
                FoldclipError::InvalidUtf8 {
                    path: PathBuf::from(relative_path_posix),
                    source: err,
                }
            } else {
                FoldclipError::Io(err)
            }
        })?;
    if (bytes_read as u64) > max_bytes {
        return Err(FoldclipError::PayloadTooLarge {
            kind,
            byte_size: bytes_read as u64,
            max_bytes,
        });
    }
    Ok(content)
}

pub(super) fn build_group_metadata_override(
    name: &str,
    default_name: &str,
    order: Option<i32>,
    default_order: Option<i32>,
    enabled: bool,
) -> Option<SnippetGroupMetadata> {
    let needs_name = name != default_name;
    let needs_order = match order {
        Some(o) => default_order != Some(o),
        None => default_order.is_some(),
    };
    let needs_enabled = !enabled;

    if !needs_name && !needs_order && !needs_enabled {
        return None;
    }

    Some(SnippetGroupMetadata {
        schema: CURRENT_FOLDER_META_SCHEMA,
        name: needs_name.then(|| name.to_owned()),
        order: needs_order.then_some(order).flatten(),
        enabled: needs_enabled.then_some(false),
    })
}

pub(super) fn require_non_blank<'a>(raw: &'a str, label: &str) -> Result<&'a str, FoldclipError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(FoldclipError::InvalidInput(format!(
            "{label} cannot be empty"
        )));
    }
    Ok(trimmed)
}

pub(super) fn format_prefixed_name(order: Option<i32>, stem: &str) -> String {
    match order {
        Some(n) if n >= 0 => format!("{n:02}_{stem}"),
        _ => stem.to_owned(),
    }
}

pub(super) fn parse_snippet_filename(filename: &str) -> (Option<i32>, String) {
    let stem = match filename.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem,
        _ => filename,
    };
    let (order, title) = parse_order_prefix(stem);
    (order, title.to_owned())
}

/// Filesystem stem the filename allocator derives from a snippet title.
pub(super) fn snippet_filename_stem(title: &str) -> String {
    sanitize_fs_segment(title, DEFAULT_SNIPPET_FALLBACK_STEM)
}

/// Returns the placeholder base ([`PLACEHOLDER_SNIPPET_TITLE`] or the `snippet` fallback stem)
/// when `stem` is that base, optionally followed by a duplicate suffix (`-2` from the filename
/// allocator, ` (3)` from external import's title de-duplication). `stem` must already have its
/// `NN_` order prefix stripped; any other stem is a user-chosen name and returns `None`.
pub(super) fn placeholder_snippet_base(stem: &str) -> Option<&'static str> {
    [PLACEHOLDER_SNIPPET_TITLE, DEFAULT_SNIPPET_FALLBACK_STEM]
        .into_iter()
        .find(|base| stem == *base || stem.strip_prefix(base).is_some_and(is_duplicate_suffix))
}

fn is_duplicate_suffix(suffix: &str) -> bool {
    fn digits(raw: &str) -> bool {
        !raw.is_empty() && raw.bytes().all(|b| b.is_ascii_digit())
    }
    match suffix.strip_prefix('-') {
        Some(rest) => digits(rest),
        None => suffix
            .strip_prefix(" (")
            .and_then(|rest| rest.strip_suffix(')'))
            .is_some_and(digits),
    }
}

pub(super) fn default_group_order_and_name(dir_rel_posix: &str) -> (Option<i32>, String) {
    let mut parts = Vec::new();
    let mut effective_order = None;
    for segment in dir_rel_posix.split('/') {
        let (order, clean) = parse_order_prefix(segment);
        if order.is_some() {
            effective_order = order;
        }
        parts.push(clean);
    }
    (effective_order, parts.join("/"))
}

pub(super) fn normalize_snippet_relative_path(
    relative_path: &str,
) -> Result<String, FoldclipError> {
    let segments = validate_relative_segments(relative_path)?;
    if segments.len() < 2 || segments[0] != SNIPPETS_DIR_NAME {
        return Err(FoldclipError::InvalidPath(format!(
            "snippet path must reside inside {SNIPPETS_DIR_NAME}/: {relative_path}"
        )));
    }
    let filename = segments.last().copied().unwrap_or_default();
    if filename == FOLDER_META_FILE_NAME {
        return Err(FoldclipError::InvalidPath(format!(
            "cannot treat {FOLDER_META_FILE_NAME} as a snippet: {relative_path}"
        )));
    }
    let ext = Path::new(filename)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default();
    if !is_supported_snippet_extension(ext) {
        return Err(FoldclipError::InvalidPath(format!(
            "unsupported snippet extension for {relative_path}"
        )));
    }
    let normalized = segments.join("/");
    if should_ignore_path(Path::new(&normalized)) {
        return Err(FoldclipError::InvalidPath(format!(
            "ignored path is not accessible as a snippet: {normalized}"
        )));
    }
    Ok(normalized)
}

pub(super) fn normalize_group_dir_under_snippets(group_id: &str) -> Result<String, FoldclipError> {
    if group_id == UNCATEGORIZED_GROUP_ID {
        return Err(FoldclipError::InvalidInput(
            "cannot mutate the virtual uncategorized group".to_owned(),
        ));
    }
    let segments = validate_relative_segments(group_id)?;
    let under_snippets = if segments.first().copied() == Some(SNIPPETS_DIR_NAME) {
        &segments[1..]
    } else {
        &segments[..]
    };
    if under_snippets.is_empty() {
        return Err(FoldclipError::InvalidPath(format!(
            "group ID cannot point to snippets root: {group_id}"
        )));
    }
    let rel_to_sync_folder = format!("{SNIPPETS_DIR_NAME}/{}", under_snippets.join("/"));
    if should_ignore_path(Path::new(&rel_to_sync_folder)) {
        return Err(FoldclipError::InvalidPath(format!(
            "ignored directory cannot be used as a snippet group: {rel_to_sync_folder}"
        )));
    }
    Ok(under_snippets.join("/"))
}

fn validate_relative_segments(raw_path: &str) -> Result<Vec<&str>, FoldclipError> {
    if raw_path.is_empty()
        || raw_path.trim() != raw_path
        || raw_path.contains('\\')
        || raw_path.starts_with('/')
    {
        return Err(FoldclipError::InvalidPath(format!(
            "invalid relative path: {raw_path}"
        )));
    }
    let mut segments = Vec::new();
    for segment in raw_path.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(FoldclipError::InvalidPath(format!(
                "invalid path segment in: {raw_path}"
            )));
        }
        for comp in Path::new(segment).components() {
            if !matches!(comp, Component::Normal(_)) {
                return Err(FoldclipError::InvalidPath(format!(
                    "unsafe path component in: {raw_path}"
                )));
            }
        }
        segments.push(segment);
    }
    Ok(segments)
}

pub(super) fn sanitize_fs_segment(raw: &str, fallback: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.trim().chars() {
        if matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || ch.is_control() {
            out.push('-');
        } else {
            out.push(ch);
        }
    }
    let cleaned = out.trim_matches(|c: char| c == '.' || c.is_whitespace());
    if cleaned.is_empty()
        || cleaned == FOLDER_META_FILE_NAME
        || should_ignore_path(Path::new(cleaned))
    {
        fallback.to_owned()
    } else {
        cleaned.to_owned()
    }
}

pub(super) fn allocate_unique_snippet_filename(
    dir: &Path,
    title: &str,
    order: Option<i32>,
) -> Result<String, FoldclipError> {
    allocate_unique_snippet_filename_with_ext(dir, title, order, "md", None)
}

pub(super) fn allocate_unique_snippet_filename_with_ext(
    dir: &Path,
    title: &str,
    order: Option<i32>,
    ext: &str,
    exclude_existing: Option<&str>,
) -> Result<String, FoldclipError> {
    let safe_stem = snippet_filename_stem(title);
    let base_stem = format_prefixed_name(order, &safe_stem);

    let mut existing = BTreeSet::new();
    for entry_res in fs::read_dir(dir)? {
        let entry = entry_res?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if exclude_existing == Some(name.as_str()) {
            continue;
        }
        existing.insert(name);
    }

    let candidate = format!("{base_stem}.{ext}");
    if !existing.contains(&candidate) && !should_ignore_path(Path::new(&candidate)) {
        return Ok(candidate);
    }

    let mut suffix = 2u32;
    loop {
        let numbered = format!("{base_stem}-{suffix}.{ext}");
        if !existing.contains(&numbered) && !should_ignore_path(Path::new(&numbered)) {
            return Ok(numbered);
        }
        suffix += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholder_snippet_base_matches_bare_and_duplicated_stems_only() {
        for stem in [
            "未命名片段",
            "未命名片段-2",
            "未命名片段 (3)",
            "snippet",
            "snippet-7",
            "snippet (12)",
        ] {
            assert!(placeholder_snippet_base(stem).is_some(), "{stem}");
        }
        for stem in [
            "未命名片段技巧",
            "mysnippet",
            "snippet-2final",
            "snippet (",
            "snippet ()",
            "snippet-",
            "snippet ",
        ] {
            assert!(placeholder_snippet_base(stem).is_none(), "{stem}");
        }
        assert_eq!(
            placeholder_snippet_base("未命名片段-2"),
            Some(PLACEHOLDER_SNIPPET_TITLE)
        );
        assert_eq!(
            placeholder_snippet_base("snippet (3)"),
            Some(DEFAULT_SNIPPET_FALLBACK_STEM)
        );
    }

    #[test]
    fn sanitize_fs_segment_falls_back_on_ignored_or_blank_names() {
        assert_eq!(
            sanitize_fs_segment("Thumbs.db", DEFAULT_GROUP_FALLBACK_DIR),
            DEFAULT_GROUP_FALLBACK_DIR
        );
        assert_eq!(
            sanitize_fs_segment("  ...  ", DEFAULT_GROUP_FALLBACK_DIR),
            DEFAULT_GROUP_FALLBACK_DIR
        );
        assert_eq!(
            sanitize_fs_segment(FOLDER_META_FILE_NAME, DEFAULT_GROUP_FALLBACK_DIR),
            DEFAULT_GROUP_FALLBACK_DIR
        );
    }
}
