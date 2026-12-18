use std::fs;
use std::path::{Path, PathBuf};

use super::format::{
    parse_order_prefix, parse_snippet_content, read_folder_metadata, render_snippet_content,
    write_folder_metadata,
};
use super::path::{
    allocate_unique_snippet_filename, allocate_unique_snippet_filename_with_ext,
    build_group_metadata_override, default_group_order_and_name, format_prefixed_name,
    normalize_group_dir_under_snippets, normalize_snippet_relative_path, parse_snippet_filename,
    read_bounded_utf8_file, require_non_blank, sanitize_fs_segment, snippet_filename_stem,
    DEFAULT_GROUP_FALLBACK_DIR, SNIPPET_READ_LIMIT_BYTES,
};
use super::scan::{
    build_snippet_from_parsed, count_direct_snippets_in_dir, read_snippet,
    resolve_group_enabled_chain, resolve_owning_group_for_file,
};
use super::{
    CreateSnippetGroupRequest, CreateSnippetRequest, OrderUpdate, SnippetRenderInput,
    UpdateSnippetGroupRequest, UpdateSnippetRequest, CURRENT_FOLDER_META_SCHEMA,
    DEFAULT_SORT_ORDER, FOLDER_META_FILE_NAME, UNCATEGORIZED_GROUP_ID,
};
use crate::clip::to_posix_relative_path;
use crate::error::FoldclipError;
use crate::model::{ClipKind, Snippet, SnippetGroup};
use crate::sync_folder::{atomic_write, should_ignore_path, SyncFolder, SNIPPETS_DIR_NAME};

/// Creates a new `Snippet Group` directory under `snippets/`.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidInput`] if `request.name` is blank,
/// [`FoldclipError::InvalidPath`] if the sanitized directory name would be ignored by scanners,
/// [`FoldclipError::AlreadyExists`] if the target directory already exists, or
/// [`FoldclipError::Io`] / [`FoldclipError::SnippetGroupMetadataSerialize`] on persistence failure.
pub fn create_snippet_group(
    folder: &SyncFolder,
    request: &CreateSnippetGroupRequest,
) -> Result<SnippetGroup, FoldclipError> {
    create_snippet_group_inner(folder, request, false)
}

pub(crate) fn create_unique_snippet_group(
    folder: &SyncFolder,
    request: &CreateSnippetGroupRequest,
) -> Result<SnippetGroup, FoldclipError> {
    create_snippet_group_inner(folder, request, true)
}

fn create_snippet_group_inner(
    folder: &SyncFolder,
    request: &CreateSnippetGroupRequest,
    allocate_suffix_on_collision: bool,
) -> Result<SnippetGroup, FoldclipError> {
    let trimmed_name = require_non_blank(&request.name, "snippet group name")?;
    let safe_stem = sanitize_fs_segment(trimmed_name, DEFAULT_GROUP_FALLBACK_DIR);
    let base_segment = format_prefixed_name(request.order, &safe_stem);

    let snippets_root = folder.snippets_dir();
    fs::create_dir_all(&snippets_root)?;

    let mut suffix = 1_u32;
    let (dir_segment, rel_to_sync_folder, dir_path) = loop {
        let candidate = if suffix == 1 {
            base_segment.clone()
        } else {
            format!("{base_segment}-{suffix}")
        };
        let rel = format!("{SNIPPETS_DIR_NAME}/{candidate}");
        if should_ignore_path(Path::new(&rel)) {
            if suffix == 1 && !allocate_suffix_on_collision {
                return Err(FoldclipError::InvalidPath(format!(
                    "generated snippet group directory would be ignored: {rel}"
                )));
            }
            suffix += 1;
            continue;
        }
        let path = snippets_root.join(&candidate);
        if path.exists() {
            if !allocate_suffix_on_collision {
                return Err(FoldclipError::AlreadyExists(format!(
                    "snippet group directory already exists: {candidate}"
                )));
            }
            suffix += 1;
            continue;
        }
        break (candidate, rel, path);
    };

    fs::create_dir_all(&dir_path)?;

    let (default_order, default_name) = default_group_order_and_name(&dir_segment);
    if let Some(meta) = build_group_metadata_override(
        trimmed_name,
        &default_name,
        request.order,
        default_order,
        request.enabled,
    ) {
        write_folder_metadata(&dir_path, &meta)?;
    }

    Ok(SnippetGroup {
        id: rel_to_sync_folder,
        name: trimmed_name.to_owned(),
        dir_name: dir_segment,
        order: request
            .order
            .or(default_order)
            .unwrap_or(DEFAULT_SORT_ORDER),
        enabled: request.enabled,
        snippet_count: 0,
    })
}

/// Updates metadata (`_folder.toml`) for an existing `Snippet Group`.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidInput`] for the virtual uncategorized group or blank names,
/// [`FoldclipError::InvalidPath`] for malformed or ignored group IDs,
/// [`FoldclipError::NotFound`] if the group directory does not exist, or
/// [`FoldclipError::Io`] / [`FoldclipError::SnippetGroupMetadataSerialize`] on failure.
pub fn update_snippet_group(
    folder: &SyncFolder,
    group_id: &str,
    request: &UpdateSnippetGroupRequest,
) -> Result<SnippetGroup, FoldclipError> {
    let mut dir_rel_under_snippets = normalize_group_dir_under_snippets(group_id)?;
    let mut dir_path = folder.snippets_dir().join(&dir_rel_under_snippets);
    if !dir_path.is_dir() {
        return Err(FoldclipError::NotFound(format!(
            "snippet group not found: {group_id}"
        )));
    }

    let existing_meta = read_folder_metadata(&dir_path)?.unwrap_or_default();
    let (mut default_order, mut default_name) =
        default_group_order_and_name(&dir_rel_under_snippets);

    // Clearing the order of a group whose order comes from its directory prefix must strip
    // the prefix itself: there is no metadata override to remove, and leaving the prefix in
    // place would make the cleared order silently fall back to the prefixed default (and
    // needlessly persist a schema-only `_folder.toml`).
    if request.order == OrderUpdate::Clear && default_order.is_some() {
        let stripped_rel = strip_last_order_prefix(&dir_rel_under_snippets);
        if stripped_rel != dir_rel_under_snippets {
            let new_dir_path = allocate_unique_dir_path(&folder.snippets_dir(), &stripped_rel);
            fs::rename(&dir_path, &new_dir_path)?;
            let actual_rel = new_dir_path
                .strip_prefix(folder.snippets_dir())
                .map_err(|_| {
                    FoldclipError::InvalidPath("renamed group escaped snippets root".to_owned())
                })?;
            dir_rel_under_snippets = to_posix_relative_path(actual_rel);
            dir_path = new_dir_path;
            let (order, name) = default_group_order_and_name(&dir_rel_under_snippets);
            default_order = order;
            default_name = name;
        }
    }

    let next_name = match &request.name {
        Some(raw) => require_non_blank(raw, "snippet group name")?.to_owned(),
        None => existing_meta
            .name
            .clone()
            .unwrap_or_else(|| default_name.clone()),
    };

    let next_order = match request.order {
        OrderUpdate::Keep => existing_meta.order.or(default_order),
        OrderUpdate::Clear => None,
        OrderUpdate::Set(order) => Some(order),
    };

    let next_enabled = request
        .enabled
        .unwrap_or_else(|| existing_meta.enabled.unwrap_or(true));

    let meta_path = dir_path.join(FOLDER_META_FILE_NAME);
    if let Some(meta) = build_group_metadata_override(
        &next_name,
        &default_name,
        next_order,
        default_order,
        next_enabled,
    ) {
        write_folder_metadata(&dir_path, &meta)?;
    } else if meta_path.exists() {
        let mut updated_meta = existing_meta;
        updated_meta.schema = CURRENT_FOLDER_META_SCHEMA;
        updated_meta.name = None;
        updated_meta.order = None;
        updated_meta.enabled = None;
        write_folder_metadata(&dir_path, &updated_meta)?;
    }

    let canonical_id = format!("{SNIPPETS_DIR_NAME}/{dir_rel_under_snippets}");
    let effective_enabled = resolve_group_enabled_chain(folder, &dir_rel_under_snippets)?;
    let snippet_count = count_direct_snippets_in_dir(&dir_path, &canonical_id)?;
    Ok(SnippetGroup {
        id: canonical_id,
        name: next_name,
        dir_name: dir_rel_under_snippets,
        order: next_order.or(default_order).unwrap_or(DEFAULT_SORT_ORDER),
        enabled: effective_enabled,
        snippet_count,
    })
}

/// Removes the numeric sort prefix from the last segment of a group-relative directory path.
fn strip_last_order_prefix(dir_rel_under_snippets: &str) -> String {
    let (parent, last) = match dir_rel_under_snippets.rsplit_once('/') {
        Some((parent, last)) => (Some(parent), last),
        None => (None, dir_rel_under_snippets),
    };
    let (_, clean) = parse_order_prefix(last);
    let stripped_last = if clean.is_empty() { last } else { clean };
    match parent {
        Some(parent) => format!("{parent}/{stripped_last}"),
        None => stripped_last.to_owned(),
    }
}

/// Returns `snippets_dir/<rel>` if free, otherwise the first free `-2`, `-3`, ... suffix
/// variant of its last segment.
fn allocate_unique_dir_path(snippets_dir: &Path, rel_under_snippets: &str) -> PathBuf {
    let candidate = snippets_dir.join(rel_under_snippets);
    if fs::symlink_metadata(&candidate).is_err() {
        return candidate;
    }
    let (parent_rel, last) = match rel_under_snippets.rsplit_once('/') {
        Some((parent, last)) => (Some(parent), last),
        None => (None, rel_under_snippets),
    };
    let mut suffix = 2_u32;
    loop {
        let suffixed_last = format!("{last}-{suffix}");
        let suffixed_rel = match parent_rel {
            Some(parent) => format!("{parent}/{suffixed_last}"),
            None => suffixed_last,
        };
        let candidate = snippets_dir.join(suffixed_rel);
        if fs::symlink_metadata(&candidate).is_err() {
            return candidate;
        }
        suffix += 1;
    }
}

/// Deletes an existing `Snippet Group` directory and all its files from `snippets/`.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidInput`] for the virtual uncategorized group,
/// [`FoldclipError::InvalidPath`] for invalid IDs, [`FoldclipError::NotFound`] if the directory
/// does not exist, or [`FoldclipError::Io`] on removal failure.
pub fn delete_snippet_group(folder: &SyncFolder, group_id: &str) -> Result<(), FoldclipError> {
    let dir_rel_under_snippets = normalize_group_dir_under_snippets(group_id)?;
    let dir_path = folder.snippets_dir().join(&dir_rel_under_snippets);
    if !dir_path.is_dir() {
        return Err(FoldclipError::NotFound(format!(
            "snippet group not found: {group_id}"
        )));
    }
    fs::remove_dir_all(&dir_path)?;
    Ok(())
}

/// Creates a new `.md` `Snippet` file inside the specified `Snippet Group`.
///
/// Follows the restraint rule: when `enabled == true` and title/order match the generated filename,
/// no YAML frontmatter is written.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidInput`] if `request.title` is blank,
/// [`FoldclipError::InvalidPath`] if `group_id` is malformed or ignored,
/// [`FoldclipError::NotFound`] if the target group directory does not exist, or
/// [`FoldclipError::Io`] on filesystem write failure.
pub fn create_snippet(
    folder: &SyncFolder,
    request: &CreateSnippetRequest,
) -> Result<Snippet, FoldclipError> {
    let trimmed_title = require_non_blank(&request.title, "snippet title")?;

    let (target_dir, dir_rel_prefix) =
        if request.group_id.is_empty() || request.group_id == UNCATEGORIZED_GROUP_ID {
            let root = folder.snippets_dir();
            fs::create_dir_all(&root)?;
            (root, SNIPPETS_DIR_NAME.to_owned())
        } else {
            let dir_rel = normalize_group_dir_under_snippets(&request.group_id)?;
            let dir_path = folder.snippets_dir().join(&dir_rel);
            if !dir_path.is_dir() {
                return Err(FoldclipError::NotFound(format!(
                    "snippet group not found: {}",
                    request.group_id
                )));
            }
            (dir_path, format!("{SNIPPETS_DIR_NAME}/{dir_rel}"))
        };

    let filename = allocate_unique_snippet_filename(&target_dir, trimmed_title, request.order)?;
    let rendered = render_snippet_content(&SnippetRenderInput {
        filename: &filename,
        title: trimmed_title,
        order: request.order,
        enabled: request.enabled,
        foldclip_yaml: None,
        body: &request.body,
    });

    atomic_write(&target_dir.join(&filename), rendered.as_bytes())?;
    let relative_path = format!("{dir_rel_prefix}/{filename}");
    read_snippet(folder, &relative_path)
}

/// Updates an existing `Snippet` file using atomic write and the restraint rule.
///
/// The file is renamed (through the same allocator as [`create_snippet`], keeping the original
/// extension and any explicit order as an `NN_` prefix) whenever the request carries a title
/// that the current filename does not express, placeholder-named or user-named alike (ADR
/// 0007, revised): a legacy Frontmatter `title:` alias therefore heals on the next save that
/// re-sends it, while a save without a title never renames. The order being cleared on a
/// filename with a numeric prefix renames too. A name that differs from the target only by
/// letter case is kept, and a `-N` suffix from a collision leaves the title as a Frontmatter
/// alias. The returned `summary.relative_path` is always the path the file ends up at.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidInput`] for blank titles, [`FoldclipError::InvalidPath`] for
/// malformed paths, [`FoldclipError::NotFound`] if the target snippet does not exist,
/// [`FoldclipError::PayloadTooLarge`] / [`FoldclipError::InvalidUtf8`] on invalid existing payload,
/// or [`FoldclipError::Io`] on filesystem I/O failure.
pub fn update_snippet(
    folder: &SyncFolder,
    relative_path: &str,
    request: &UpdateSnippetRequest,
) -> Result<Snippet, FoldclipError> {
    let normalized_rel = normalize_snippet_relative_path(relative_path)?;
    let full_path = folder.root().join(&normalized_rel);
    if !full_path.is_file() {
        return Err(FoldclipError::NotFound(format!(
            "snippet not found: {normalized_rel}"
        )));
    }

    let raw = read_bounded_utf8_file(
        &full_path,
        &normalized_rel,
        SNIPPET_READ_LIMIT_BYTES,
        ClipKind::Text,
    )?;
    let parsed = parse_snippet_content(&raw);
    let filename = Path::new(&normalized_rel)
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| FoldclipError::InvalidPath(format!("invalid filename: {normalized_rel}")))?;
    let (filename_order, filename_title) = parse_snippet_filename(filename);
    let current_title = parsed
        .frontmatter
        .as_ref()
        .and_then(|fm| fm.title.as_deref())
        .unwrap_or(filename_title.as_str());

    let requested_title = request
        .title
        .as_deref()
        .map(|title| require_non_blank(title, "snippet title"))
        .transpose()?;
    let next_title = requested_title.unwrap_or(current_title).to_owned();

    let existing_explicit_order = parsed
        .frontmatter
        .as_ref()
        .and_then(|fm| fm.order)
        .or(filename_order);
    let next_order = match request.order {
        OrderUpdate::Keep => existing_explicit_order,
        OrderUpdate::Clear => None,
        OrderUpdate::Set(order) => Some(order),
    };

    let existing_own_enabled = parsed
        .frontmatter
        .as_ref()
        .and_then(|fm| fm.enabled)
        .unwrap_or(true);
    let next_enabled = request.enabled.unwrap_or(existing_own_enabled);
    let next_body = request.body.as_deref().unwrap_or(&parsed.body);
    let foldclip_yaml = parsed
        .frontmatter
        .as_ref()
        .and_then(|fm| fm.foldclip_yaml.as_deref());

    let mut target_rel = normalized_rel.clone();
    let mut target_full_path = full_path.clone();

    // Two reasons to rename, both through the one allocator:
    // - the request carries a title the filename does not express (ADR 0007, revised): the
    //   filename follows every title, so a placeholder filename (`未命名片段.md`,
    //   `snippet-2.txt`, `03_未命名片段.md`, …) is merely the first instance of the rule and
    //   a legacy `title:` alias heals on the next save that re-sends its title;
    // - clearing the order on a filename with a numeric prefix (e.g. `01_foo.md`) renames away the
    //   prefix so the cleared order persists across re-scans.
    let title_changed =
        requested_title.is_some_and(|title| snippet_filename_stem(title) != filename_title);
    let clears_prefix = matches!(request.order, OrderUpdate::Clear) && filename_order.is_some();
    if title_changed || clears_prefix {
        if let Some(parent_dir) = full_path.parent() {
            let ext = Path::new(filename)
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("md");
            let renamed = allocate_unique_snippet_filename_with_ext(
                parent_dir,
                &next_title,
                next_order,
                ext,
                Some(filename),
            )?;
            // A name differing from the current one only by letter case (any script:
            // `snippet.md` → `Snippet.md`, `Дома.md` → `дома.md`) is the same directory entry
            // on a case-insensitive volume, and so is any name that already resolves there
            // (a Unicode-normalization variant, a case variant of another file). Renaming
            // there and deleting the old name would delete a body, so the file stays put and
            // gets a `title:` alias.
            let same_entry = renamed.to_lowercase() == filename.to_lowercase()
                || fs::symlink_metadata(parent_dir.join(&renamed)).is_ok();
            if !same_entry {
                target_rel = match normalized_rel.rsplit_once('/') {
                    Some((prefix, _)) => format!("{prefix}/{renamed}"),
                    None => renamed,
                };
                target_full_path = folder.root().join(&target_rel);
            }
        }
    }

    let target_filename = Path::new(&target_rel)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(filename);

    let rendered = render_snippet_content(&SnippetRenderInput {
        filename: target_filename,
        title: &next_title,
        order: next_order,
        enabled: next_enabled,
        foldclip_yaml,
        body: next_body,
    });

    atomic_write(&target_full_path, rendered.as_bytes())?;
    if target_full_path != full_path {
        let _ = fs::remove_file(&full_path);
    }

    let owning = resolve_owning_group_for_file(folder, &target_rel)?;
    let parsed_after = parse_snippet_content(&rendered);
    Ok(build_snippet_from_parsed(
        target_filename,
        &target_rel,
        &owning,
        parsed_after,
    ))
}

/// Deletes an existing `Snippet` file from disk.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidPath`] if `relative_path` is malformed,
/// [`FoldclipError::NotFound`] if the file does not exist, or [`FoldclipError::Io`] on removal failure.
pub fn delete_snippet(folder: &SyncFolder, relative_path: &str) -> Result<(), FoldclipError> {
    let normalized_rel = normalize_snippet_relative_path(relative_path)?;
    let full_path = folder.root().join(&normalized_rel);
    if !full_path.is_file() {
        return Err(FoldclipError::NotFound(format!(
            "snippet not found: {normalized_rel}"
        )));
    }
    fs::remove_file(&full_path)?;
    Ok(())
}
