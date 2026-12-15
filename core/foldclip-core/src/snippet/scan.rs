use std::fs;
use std::path::{Path, PathBuf};

use super::format::{is_supported_snippet_extension, parse_snippet_content, read_folder_metadata};
use super::path::{
    default_group_order_and_name, normalize_snippet_relative_path, parse_snippet_filename,
    read_bounded_utf8_file, SNIPPET_READ_LIMIT_BYTES,
};
use super::{
    ParsedSnippetContent, SnippetCatalog, SnippetGroupMetadata, SnippetScanWarning,
    SnippetWarningKind, DEFAULT_SORT_ORDER, FOLDER_META_FILE_NAME, UNCATEGORIZED_GROUP_ID,
    UNCATEGORIZED_GROUP_NAME,
};
use crate::clip::to_posix_relative_path;
use crate::error::FoldclipError;
use crate::model::{ClipKind, Snippet, SnippetGroup, SnippetSummary};
use crate::sync_folder::{
    is_syncthing_conflict, should_ignore_path, SyncFolder, SNIPPETS_DIR_NAME,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct OwningGroupContext {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScanMode {
    Full,
    GroupsOnly,
}

/// Scans `snippets/` in `folder` and returns sorted `SnippetGroup` and `Snippet` entries.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidPath`] if `<Sync Folder>/snippets` exists as a non-directory,
/// or [`FoldclipError::Io`] if directory traversal fails. Individual unreadable `.md`/`.txt` files
/// and `_folder.sync-conflict-*.toml` files are recorded in `SnippetCatalog::warnings`.
pub fn scan_snippets(folder: &SyncFolder) -> Result<SnippetCatalog, FoldclipError> {
    scan_snippets_with_mode(folder, ScanMode::Full)
}

/// Lists all discovered `Snippet Group` entries under `snippets/` without reading snippet bodies.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidPath`] if `<Sync Folder>/snippets` exists as a non-directory,
/// or [`FoldclipError::Io`] if directory traversal fails.
pub fn list_snippet_groups(folder: &SyncFolder) -> Result<Vec<SnippetGroup>, FoldclipError> {
    Ok(scan_snippets_with_mode(folder, ScanMode::GroupsOnly)?.groups)
}

/// Lists all discovered `Snippet` entries under `snippets/` in display order.
///
/// # Errors
///
/// Propagates any scan failure from [`scan_snippets`].
pub fn list_snippets(folder: &SyncFolder) -> Result<Vec<Snippet>, FoldclipError> {
    Ok(scan_snippets(folder)?.snippets)
}

/// Reads a single `Snippet` identified by its `Sync Folder`-relative path (e.g. `snippets/work/a.md`).
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidPath`] if `relative_path` is malformed or outside `snippets/`,
/// [`FoldclipError::NotFound`] if the file does not exist, [`FoldclipError::PayloadTooLarge`] if
/// the file exceeds 10 MiB, [`FoldclipError::InvalidUtf8`] if the file is not valid UTF-8, or
/// [`FoldclipError::Io`] on underlying I/O failure.
pub fn read_snippet(folder: &SyncFolder, relative_path: &str) -> Result<Snippet, FoldclipError> {
    let normalized_rel = normalize_snippet_relative_path(relative_path)?;
    let full_path = folder.root().join(&normalized_rel);
    if !full_path.is_file() {
        return Err(FoldclipError::NotFound(format!(
            "snippet not found: {normalized_rel}"
        )));
    }

    let owning = resolve_owning_group_for_file(folder, &normalized_rel)?;
    load_snippet_file(&full_path, &normalized_rel, &owning)
}

fn scan_snippets_with_mode(
    folder: &SyncFolder,
    mode: ScanMode,
) -> Result<SnippetCatalog, FoldclipError> {
    let snippets_root = folder.snippets_dir();
    if !snippets_root.exists() {
        return Ok(SnippetCatalog::default());
    }
    if !snippets_root.is_dir() {
        return Err(FoldclipError::InvalidPath(format!(
            "snippets path is not a directory: {}",
            snippets_root.display()
        )));
    }

    let mut catalog = SnippetCatalog::default();
    scan_directory(&snippets_root, &snippets_root, true, mode, &mut catalog)?;

    catalog.groups.sort_by(|a, b| {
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

    catalog.snippets.sort_by(|a, b| {
        (
            a.summary.order,
            a.summary.title.to_lowercase(),
            &a.summary.relative_path,
        )
            .cmp(&(
                b.summary.order,
                b.summary.title.to_lowercase(),
                &b.summary.relative_path,
            ))
    });

    Ok(catalog)
}

fn scan_directory(
    snippets_root: &Path,
    current_dir: &Path,
    parent_enabled: bool,
    mode: ScanMode,
    catalog: &mut SnippetCatalog,
) -> Result<(), FoldclipError> {
    let dir_rel_under_snippets = current_dir
        .strip_prefix(snippets_root)
        .map_err(|_| FoldclipError::InvalidPath("directory escaped snippets root".to_owned()))?;
    let is_root = dir_rel_under_snippets.as_os_str().is_empty();

    let folder_meta = if is_root {
        None
    } else {
        read_folder_metadata(current_dir).unwrap_or_else(|err| {
            let rel_meta = format!(
                "{SNIPPETS_DIR_NAME}/{}/{}",
                to_posix_relative_path(dir_rel_under_snippets),
                FOLDER_META_FILE_NAME
            );
            catalog.warnings.push(SnippetScanWarning {
                relative_path: rel_meta,
                kind: SnippetWarningKind::SkippedFile,
                message: err.to_string(),
            });
            Some(SnippetGroupMetadata::default())
        })
    };

    let effective_enabled = if is_root {
        true
    } else {
        parent_enabled
            && folder_meta
                .as_ref()
                .and_then(|meta| meta.enabled)
                .unwrap_or(true)
    };

    let (group_id, group_name, dir_name, group_order) = if is_root {
        (
            UNCATEGORIZED_GROUP_ID.to_owned(),
            UNCATEGORIZED_GROUP_NAME.to_owned(),
            String::new(),
            DEFAULT_SORT_ORDER,
        )
    } else {
        let dir_rel_posix = to_posix_relative_path(dir_rel_under_snippets);
        let (default_order, default_name) = default_group_order_and_name(&dir_rel_posix);
        let name = folder_meta
            .as_ref()
            .and_then(|meta| meta.name.clone())
            .unwrap_or(default_name);
        let order = folder_meta
            .as_ref()
            .and_then(|meta| meta.order)
            .or(default_order)
            .unwrap_or(DEFAULT_SORT_ORDER);
        (
            format!("{SNIPPETS_DIR_NAME}/{dir_rel_posix}"),
            name,
            dir_rel_posix,
            order,
        )
    };

    let entries = collect_visible_entries(current_dir, &dir_name, is_root)?;

    let mut child_dirs = Vec::new();
    let mut snippet_count = 0usize;

    for (name, entry_path, file_type) in entries {
        if file_type.is_dir() {
            child_dirs.push(entry_path);
            continue;
        }
        if !file_type.is_file() || name == FOLDER_META_FILE_NAME {
            continue;
        }

        let rel_to_sync_folder = if is_root {
            format!("{SNIPPETS_DIR_NAME}/{name}")
        } else {
            format!("{SNIPPETS_DIR_NAME}/{dir_name}/{name}")
        };

        if is_folder_meta_conflict(&name) {
            catalog.warnings.push(SnippetScanWarning {
                relative_path: rel_to_sync_folder,
                kind: SnippetWarningKind::GroupMetadataConflict,
                message: "Syncthing conflict copy detected for _folder.toml".to_owned(),
            });
            continue;
        }

        if !has_supported_snippet_extension(&entry_path) {
            continue;
        }

        if mode == ScanMode::GroupsOnly {
            snippet_count += 1;
            continue;
        }

        let owning = OwningGroupContext {
            id: group_id.clone(),
            name: group_name.clone(),
            enabled: effective_enabled,
        };
        match load_snippet_file(&entry_path, &rel_to_sync_folder, &owning) {
            Ok(snippet) => {
                snippet_count += 1;
                catalog.snippets.push(snippet);
            }
            Err(err) => {
                catalog.warnings.push(SnippetScanWarning {
                    relative_path: rel_to_sync_folder,
                    kind: SnippetWarningKind::SkippedFile,
                    message: err.to_string(),
                });
            }
        }
    }

    let is_top_level_subdir = !is_root && dir_rel_under_snippets.components().count() == 1;
    let should_emit_group = if is_root {
        snippet_count > 0
    } else {
        snippet_count > 0 || folder_meta.is_some() || (is_top_level_subdir && child_dirs.is_empty())
    };

    if should_emit_group {
        catalog.groups.push(SnippetGroup {
            id: group_id,
            name: group_name,
            dir_name,
            order: group_order,
            enabled: effective_enabled,
            snippet_count,
        });
    }

    for child_dir in child_dirs {
        scan_directory(snippets_root, &child_dir, effective_enabled, mode, catalog)?;
    }

    Ok(())
}

fn collect_visible_entries(
    dir: &Path,
    dir_rel_posix: &str,
    is_root: bool,
) -> Result<Vec<(String, PathBuf, fs::FileType)>, FoldclipError> {
    let mut entries = Vec::new();
    for entry_res in fs::read_dir(dir)? {
        let entry = entry_res?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let entry_path = entry.path();
        let rel_to_sync_folder = if is_root {
            PathBuf::from(SNIPPETS_DIR_NAME).join(&name)
        } else {
            PathBuf::from(SNIPPETS_DIR_NAME)
                .join(dir_rel_posix)
                .join(&name)
        };
        if should_ignore_path(&rel_to_sync_folder) {
            continue;
        }
        let file_type = entry.file_type()?;
        entries.push((name, entry_path, file_type));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(entries)
}

pub(super) fn count_direct_snippets_in_dir(
    dir: &Path,
    canonical_group_id: &str,
) -> Result<usize, FoldclipError> {
    let dir_rel_posix = canonical_group_id
        .strip_prefix(&format!("{SNIPPETS_DIR_NAME}/"))
        .unwrap_or_default();
    let entries = collect_visible_entries(dir, dir_rel_posix, dir_rel_posix.is_empty())?;
    Ok(entries
        .into_iter()
        .filter(|(name, path, ft)| {
            ft.is_file() && name != FOLDER_META_FILE_NAME && has_supported_snippet_extension(path)
        })
        .count())
}

fn has_supported_snippet_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(is_supported_snippet_extension)
}

pub(crate) fn is_folder_meta_conflict(filename: &str) -> bool {
    filename.starts_with("_folder.sync-conflict-") && filename.ends_with(".toml")
}

fn load_snippet_file(
    full_path: &Path,
    relative_path_posix: &str,
    owning: &OwningGroupContext,
) -> Result<Snippet, FoldclipError> {
    let raw = read_bounded_utf8_file(
        full_path,
        relative_path_posix,
        SNIPPET_READ_LIMIT_BYTES,
        ClipKind::Text,
    )?;
    let parsed = parse_snippet_content(&raw);
    let filename = full_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| {
            FoldclipError::InvalidPath(format!("invalid snippet filename: {relative_path_posix}"))
        })?;
    Ok(build_snippet_from_parsed(
        filename,
        relative_path_posix,
        owning,
        parsed,
    ))
}

pub(super) fn build_snippet_from_parsed(
    filename: &str,
    relative_path_posix: &str,
    owning: &OwningGroupContext,
    parsed: ParsedSnippetContent,
) -> Snippet {
    let (filename_order, filename_title) = parse_snippet_filename(filename);

    let title = parsed
        .frontmatter
        .as_ref()
        .and_then(|fm| fm.title.clone())
        .unwrap_or(filename_title);
    let order = parsed
        .frontmatter
        .as_ref()
        .and_then(|fm| fm.order)
        .or(filename_order)
        .unwrap_or(DEFAULT_SORT_ORDER);
    let own_enabled = parsed
        .frontmatter
        .as_ref()
        .and_then(|fm| fm.enabled)
        .unwrap_or(true);

    let has_conflict = is_syncthing_conflict(Path::new(relative_path_posix));

    Snippet {
        summary: SnippetSummary {
            id: relative_path_posix.to_owned(),
            group_id: owning.id.clone(),
            group_name: owning.name.clone(),
            title,
            order,
            enabled: owning.enabled && own_enabled,
            relative_path: relative_path_posix.to_owned(),
            has_conflict,
        },
        body: parsed.body,
    }
}

pub(super) fn resolve_owning_group_for_file(
    folder: &SyncFolder,
    normalized_rel: &str,
) -> Result<OwningGroupContext, FoldclipError> {
    let under_snippets = normalized_rel
        .strip_prefix(&format!("{SNIPPETS_DIR_NAME}/"))
        .ok_or_else(|| {
            FoldclipError::InvalidPath(format!("outside snippets/: {normalized_rel}"))
        })?;

    let Some((dir_rel_posix, _)) = under_snippets.rsplit_once('/') else {
        return Ok(OwningGroupContext {
            id: UNCATEGORIZED_GROUP_ID.to_owned(),
            name: UNCATEGORIZED_GROUP_NAME.to_owned(),
            enabled: true,
        });
    };

    let (enabled, leaf_meta) = resolve_group_chain_meta(folder, dir_rel_posix)?;
    let (_, default_name) = default_group_order_and_name(dir_rel_posix);
    let group_name = leaf_meta.and_then(|m| m.name).unwrap_or(default_name);
    let group_id = format!("{SNIPPETS_DIR_NAME}/{dir_rel_posix}");
    Ok(OwningGroupContext {
        id: group_id,
        name: group_name,
        enabled,
    })
}

pub(super) fn resolve_group_enabled_chain(
    folder: &SyncFolder,
    dir_rel_posix: &str,
) -> Result<bool, FoldclipError> {
    Ok(resolve_group_chain_meta(folder, dir_rel_posix)?.0)
}

fn resolve_group_chain_meta(
    folder: &SyncFolder,
    dir_rel_posix: &str,
) -> Result<(bool, Option<SnippetGroupMetadata>), FoldclipError> {
    let mut current = folder.snippets_dir();
    let mut enabled = true;
    let mut leaf_meta = None;
    for segment in dir_rel_posix.split('/') {
        current = current.join(segment);
        let meta = read_folder_metadata(&current)?;
        if let Some(ref m) = meta {
            enabled = enabled && m.enabled.unwrap_or(true);
        }
        leaf_meta = meta;
    }
    Ok((enabled, leaf_meta))
}
