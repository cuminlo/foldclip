use std::collections::HashMap;
use std::fs;
use std::path::Path;

use super::{ExternalImportReport, ExternalImportSnippet, ExternalImportSnippetGroup};
use crate::error::FoldclipError;
use crate::model::SnippetGroup;
use crate::snippet::{
    build_group_metadata_override, create_snippet, create_snippet_group,
    default_group_order_and_name, format_prefixed_name, sanitize_fs_segment, scan_snippets,
    write_folder_metadata, CreateSnippetGroupRequest, CreateSnippetRequest,
    DEFAULT_GROUP_FALLBACK_DIR, DEFAULT_SORT_ORDER, UNCATEGORIZED_GROUP_ID,
};
use crate::sync_folder::{should_ignore_path, SyncFolder, SNIPPETS_DIR_NAME};

const FALLBACK_SNIPPET_TITLE: &str = "未命名片段";

struct GroupImportState {
    id: String,
    next_order_base: i32,
    snippets: Vec<(String, String)>,
}

pub(super) fn import_snippet_groups(
    folder: &SyncFolder,
    groups: &[ExternalImportSnippetGroup],
    report: &mut ExternalImportReport,
    written_relative_paths: &mut Vec<String>,
) -> Result<(), FoldclipError> {
    if groups.is_empty() {
        return Ok(());
    }

    let mut groups_by_name = build_group_index(folder)?;

    for input_group in groups {
        let trimmed_name = input_group.name.trim();
        if trimmed_name.is_empty() {
            report.snippets_skipped += input_group.snippets.len();
            continue;
        }

        let is_merged = groups_by_name.contains_key(trimmed_name);
        let state = if let Some(existing) = groups_by_name.get_mut(trimmed_name) {
            report.snippet_groups_merged += 1;
            existing
        } else {
            let created = create_unique_snippet_group(
                folder,
                trimmed_name,
                input_group.order,
                input_group.enabled,
            )?;
            report.snippet_groups_created += 1;
            groups_by_name.insert(
                trimmed_name.to_owned(),
                GroupImportState {
                    id: created.id,
                    next_order_base: 0,
                    snippets: Vec::new(),
                },
            );
            groups_by_name
                .get_mut(trimmed_name)
                .expect("just inserted snippet group state")
        };

        let order_base = if is_merged { state.next_order_base } else { 0 };
        for input_snippet in &input_group.snippets {
            import_single_snippet(
                folder,
                state,
                input_snippet,
                order_base,
                report,
                written_relative_paths,
            )?;
        }

        state.next_order_base =
            max_explicit_order(state.next_order_base, &input_group.snippets, order_base);
    }

    Ok(())
}

fn build_group_index(
    folder: &SyncFolder,
) -> Result<HashMap<String, GroupImportState>, FoldclipError> {
    let catalog = scan_snippets(folder)?;
    let mut max_order_by_group: HashMap<String, i32> = HashMap::new();
    let mut snippets_by_group: HashMap<String, Vec<(String, String)>> = HashMap::new();

    for snippet in catalog.snippets {
        let group_id = snippet.summary.group_id;
        if group_id == UNCATEGORIZED_GROUP_ID {
            continue;
        }
        let order = snippet.summary.order;
        if order != DEFAULT_SORT_ORDER && order >= 0 {
            let entry = max_order_by_group.entry(group_id.clone()).or_insert(0);
            *entry = (*entry).max(order);
        }
        snippets_by_group
            .entry(group_id)
            .or_default()
            .push((snippet.summary.title, snippet.body));
    }

    let mut by_name: HashMap<String, GroupImportState> = HashMap::new();
    for group in catalog.groups {
        if group.id == UNCATEGORIZED_GROUP_ID {
            continue;
        }
        let name = group.name.trim().to_owned();
        if let Some(existing) = by_name.get_mut(&name) {
            if let Some(extra) = snippets_by_group.remove(&group.id) {
                existing.snippets.extend(extra);
            }
            if let Some(extra_order) = max_order_by_group.get(&group.id) {
                existing.next_order_base = existing.next_order_base.max(*extra_order);
            }
            continue;
        }

        let next_order_base = max_order_by_group.get(&group.id).copied().unwrap_or(0);
        let snippets = snippets_by_group.remove(&group.id).unwrap_or_default();
        by_name.insert(
            name,
            GroupImportState {
                id: group.id,
                next_order_base,
                snippets,
            },
        );
    }

    Ok(by_name)
}

fn create_unique_snippet_group(
    folder: &SyncFolder,
    name: &str,
    order: Option<i32>,
    enabled: bool,
) -> Result<SnippetGroup, FoldclipError> {
    let request = CreateSnippetGroupRequest {
        name: name.to_owned(),
        order,
        enabled,
    };
    match create_snippet_group(folder, &request) {
        Ok(group) => Ok(group),
        Err(FoldclipError::AlreadyExists(_)) => {
            create_suffixed_snippet_group(folder, name, order, enabled)
        }
        Err(err) => Err(err),
    }
}

fn create_suffixed_snippet_group(
    folder: &SyncFolder,
    name: &str,
    order: Option<i32>,
    enabled: bool,
) -> Result<SnippetGroup, FoldclipError> {
    let safe_stem = sanitize_fs_segment(name, DEFAULT_GROUP_FALLBACK_DIR);
    let base_dir = format_prefixed_name(order, &safe_stem);
    let snippets_root = folder.snippets_dir();
    fs::create_dir_all(&snippets_root)?;

    let mut suffix = 2u32;
    let dir_segment = loop {
        let candidate = format!("{base_dir}-{suffix}");
        let rel = format!("{SNIPPETS_DIR_NAME}/{candidate}");
        if !snippets_root.join(&candidate).exists() && !should_ignore_path(Path::new(&rel)) {
            break candidate;
        }
        suffix += 1;
    };

    let dir_path = snippets_root.join(&dir_segment);
    fs::create_dir_all(&dir_path)?;

    let (default_order, default_name) = default_group_order_and_name(&dir_segment);
    if let Some(meta) =
        build_group_metadata_override(name, &default_name, order, default_order, enabled)
    {
        write_folder_metadata(&dir_path, &meta)?;
    }

    Ok(SnippetGroup {
        id: format!("{SNIPPETS_DIR_NAME}/{dir_segment}"),
        name: name.to_owned(),
        dir_name: dir_segment,
        order: order.or(default_order).unwrap_or(DEFAULT_SORT_ORDER),
        enabled,
        snippet_count: 0,
    })
}

fn import_single_snippet(
    folder: &SyncFolder,
    state: &mut GroupImportState,
    input: &ExternalImportSnippet,
    order_base: i32,
    report: &mut ExternalImportReport,
    written_relative_paths: &mut Vec<String>,
) -> Result<(), FoldclipError> {
    let trimmed_title = input.title.trim();
    if trimmed_title.is_empty() && input.body.is_empty() {
        report.snippets_skipped += 1;
        return Ok(());
    }
    let base_title = if trimmed_title.is_empty() {
        FALLBACK_SNIPPET_TITLE
    } else {
        trimmed_title
    };

    let Some(resolved_title) = resolve_snippet_title(&state.snippets, base_title, &input.body)
    else {
        report.snippets_deduplicated += 1;
        return Ok(());
    };

    let resolved_order = input.order.map(|ord| {
        if order_base > 0 && ord >= 0 {
            order_base.saturating_add(ord)
        } else {
            ord
        }
    });

    let created = create_snippet(
        folder,
        &CreateSnippetRequest {
            group_id: state.id.clone(),
            title: resolved_title.clone(),
            body: input.body.clone(),
            order: resolved_order,
            enabled: input.enabled,
        },
    )?;

    written_relative_paths.push(created.summary.relative_path);
    state.snippets.push((resolved_title, input.body.clone()));
    report.snippets_imported += 1;
    Ok(())
}

/// Returns `None` if an existing snippet in the group already has matching title (base or
/// suffixed) and identical body; otherwise returns the unique title (`base_title` or
/// `base_title (2)`, ...).
fn resolve_snippet_title(
    existing: &[(String, String)],
    base_title: &str,
    body: &str,
) -> Option<String> {
    if existing
        .iter()
        .any(|(title, existing_body)| title == base_title && existing_body == body)
    {
        return None;
    }

    if !existing.iter().any(|(title, _)| title == base_title) {
        return Some(base_title.to_owned());
    }

    let mut suffix = 2u32;
    loop {
        let candidate = format!("{base_title} ({suffix})");
        if existing
            .iter()
            .any(|(title, existing_body)| title == &candidate && existing_body == body)
        {
            return None;
        }
        if !existing.iter().any(|(title, _)| title == &candidate) {
            return Some(candidate);
        }
        suffix += 1;
    }
}

fn max_explicit_order(
    current_max: i32,
    imported_snippets: &[ExternalImportSnippet],
    order_base: i32,
) -> i32 {
    let mut max_val = current_max;
    for snippet in imported_snippets {
        if let Some(ord) = snippet.order {
            if ord >= 0 {
                let effective = if order_base > 0 {
                    order_base.saturating_add(ord)
                } else {
                    ord
                };
                max_val = max_val.max(effective);
            }
        }
    }
    max_val
}
