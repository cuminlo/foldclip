use std::collections::hash_map::Entry;
use std::collections::HashMap;

use super::{ExternalImportExecution, ExternalImportSnippet, ExternalImportSnippetGroup};
use crate::error::FoldclipError;
use crate::snippet::{
    create_snippet, create_unique_snippet_group, scan_snippets, CreateSnippetGroupRequest,
    CreateSnippetRequest, DEFAULT_SORT_ORDER, FOLDER_META_FILE_NAME, UNCATEGORIZED_GROUP_ID,
};
use crate::sync_folder::SyncFolder;

const FALLBACK_SNIPPET_TITLE: &str = "未命名片段";

struct ExistingSnippet {
    title: String,
    body: String,
}

struct GroupImportState {
    id: String,
    next_order_base: i32,
    snippets: Vec<ExistingSnippet>,
}

pub(super) fn import_snippet_group_batches(
    folder: &SyncFolder,
    batches: &[&[ExternalImportSnippetGroup]],
    execution: &mut ExternalImportExecution,
) -> Result<(), FoldclipError> {
    if batches.iter().all(|groups| groups.is_empty()) {
        return Ok(());
    }

    let mut groups_by_name = build_group_index(folder)?;

    for groups in batches {
        for input_group in *groups {
            import_group(folder, &mut groups_by_name, input_group, execution)?;
        }
    }

    Ok(())
}

fn import_group(
    folder: &SyncFolder,
    groups_by_name: &mut HashMap<String, GroupImportState>,
    input_group: &ExternalImportSnippetGroup,
    execution: &mut ExternalImportExecution,
) -> Result<(), FoldclipError> {
    let trimmed_name = input_group.name.trim();
    if trimmed_name.is_empty() {
        execution.report.snippets_skipped += input_group.snippets.len();
        return Ok(());
    }

    let (state, is_merged) = match groups_by_name.entry(trimmed_name.to_owned()) {
        Entry::Occupied(entry) => {
            execution.report.snippet_groups_merged += 1;
            (entry.into_mut(), true)
        }
        Entry::Vacant(entry) => {
            let created = create_unique_snippet_group(
                folder,
                &CreateSnippetGroupRequest {
                    name: trimmed_name.to_owned(),
                    order: input_group.order,
                    enabled: input_group.enabled,
                },
            )?;
            let meta_rel = format!("{}/{FOLDER_META_FILE_NAME}", created.id);
            if folder.root().join(&meta_rel).is_file() {
                execution.written_relative_paths.push(meta_rel);
            }
            execution.report.snippet_groups_created += 1;
            let state = entry.insert(GroupImportState {
                id: created.id,
                next_order_base: 0,
                snippets: Vec::new(),
            });
            (state, false)
        }
    };

    let order_base = if is_merged { state.next_order_base } else { 0 };
    for input_snippet in &input_group.snippets {
        import_single_snippet(folder, state, input_snippet, order_base, execution)?;
    }

    state.next_order_base =
        max_explicit_order(state.next_order_base, &input_group.snippets, order_base);
    Ok(())
}

fn build_group_index(
    folder: &SyncFolder,
) -> Result<HashMap<String, GroupImportState>, FoldclipError> {
    let catalog = scan_snippets(folder)?;
    let mut max_order_by_group: HashMap<String, i32> = HashMap::new();
    let mut snippets_by_group: HashMap<String, Vec<ExistingSnippet>> = HashMap::new();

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
            .push(ExistingSnippet {
                title: snippet.summary.title,
                body: snippet.body,
            });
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

fn import_single_snippet(
    folder: &SyncFolder,
    state: &mut GroupImportState,
    input: &ExternalImportSnippet,
    order_base: i32,
    execution: &mut ExternalImportExecution,
) -> Result<(), FoldclipError> {
    let trimmed_title = input.title.trim();
    if trimmed_title.is_empty() && input.body.is_empty() {
        execution.report.snippets_skipped += 1;
        return Ok(());
    }
    let base_title = if trimmed_title.is_empty() {
        FALLBACK_SNIPPET_TITLE
    } else {
        trimmed_title
    };

    let Some(resolved_title) = resolve_snippet_title(&state.snippets, base_title, &input.body)
    else {
        execution.report.snippets_deduplicated += 1;
        return Ok(());
    };

    let resolved_order = resolve_snippet_order(input.order, order_base);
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

    execution
        .written_relative_paths
        .push(created.summary.relative_path);
    state.snippets.push(ExistingSnippet {
        title: resolved_title,
        body: input.body.clone(),
    });
    execution.report.snippets_imported += 1;
    Ok(())
}

/// Returns `None` if an existing snippet in the group already has matching title (base or
/// suffixed) and identical body; otherwise returns the unique title (`base_title` or
/// `base_title (2)`, ...).
fn resolve_snippet_title(
    existing: &[ExistingSnippet],
    base_title: &str,
    body: &str,
) -> Option<String> {
    if existing
        .iter()
        .any(|item| item.title == base_title && item.body == body)
    {
        return None;
    }

    if !existing.iter().any(|item| item.title == base_title) {
        return Some(base_title.to_owned());
    }

    let mut suffix = 2u32;
    loop {
        let candidate = format!("{base_title} ({suffix})");
        if existing
            .iter()
            .any(|item| item.title == candidate && item.body == body)
        {
            return None;
        }
        if !existing.iter().any(|item| item.title == candidate) {
            return Some(candidate);
        }
        suffix += 1;
    }
}

fn resolve_snippet_order(order: Option<i32>, order_base: i32) -> Option<i32> {
    order.map(|ord| {
        if order_base > 0 && ord >= 0 {
            order_base.saturating_add(ord)
        } else {
            ord
        }
    })
}

fn max_explicit_order(
    current_max: i32,
    imported_snippets: &[ExternalImportSnippet],
    order_base: i32,
) -> i32 {
    let mut max_val = current_max;
    for snippet in imported_snippets {
        if let Some(effective) = resolve_snippet_order(snippet.order, order_base) {
            if effective >= 0 {
                max_val = max_val.max(effective);
            }
        }
    }
    max_val
}
