//! Core-owned ordering and reorder planning for `Snippet` groups and `Snippet` items.
//!
//! Clients submit their intent (which item/group moved from which index to which index) and the
//! core validates the request against its own display order, decides the minimal `_folder.toml` /
//! frontmatter updates, and applies them through the regular snippet CRUD paths so restraint,
//! rename and cache reconciliation rules stay in one place.

use super::crud::{update_snippet, update_snippet_group};
use super::path::normalize_snippet_relative_path;
use super::scan::scan_snippets;
use super::{OrderUpdate, UpdateSnippetGroupRequest, UpdateSnippetRequest, DEFAULT_SORT_ORDER};
use crate::error::FoldclipError;
use crate::model::{SnippetGroup, SnippetSummary};
use crate::sync_folder::SyncFolder;

/// Request to move one `Snippet` to another position inside its group.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SnippetMove {
    /// Owning group id (`snippets/...` or `__uncategorized__`).
    pub group_id: String,
    /// Path of the moved snippet relative to the `Sync Folder` root.
    pub relative_path: String,
    /// Zero-based position the caller believes the snippet currently occupies in core order.
    pub from_index: usize,
    /// Zero-based destination position in the same group.
    pub to_index: usize,
}

/// Paths changed by a [`move_snippet`] call, used to register self-writes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct SnippetMoveOutcome {
    /// Paths written or renamed to new locations relative to the `Sync Folder` root.
    pub written_relative_paths: Vec<String>,
    /// Old paths removed by renames relative to the `Sync Folder` root.
    pub deleted_relative_paths: Vec<String>,
}

/// Request to move one `Snippet Group` to another position in the group display order.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SnippetGroupMove {
    /// Group id (`snippets/...`) of the moved group.
    pub group_id: String,
    /// Zero-based position the caller believes the group currently occupies in core order.
    pub from_index: usize,
    /// Zero-based destination position among reorderable groups.
    pub to_index: usize,
}

/// Moves a `Snippet` within its group according to core display order.
///
/// The core validates the group membership, the caller's `from_index`, and both index bounds.
/// Moving to the same index is a no-op. Adjacent moves swap the two explicit sort orders when
/// they differ (keeping unrelated files untouched); all other moves reindex the affected list
/// from `0` in core order.
///
/// # Errors
///
/// Returns [`FoldclipError::NotFound`] if the group or snippet does not exist,
/// [`FoldclipError::InvalidPath`] if `relative_path` is malformed, and
/// [`FoldclipError::InvalidInput`] if indexes are out of range, disagree with the current core
/// order, or the affected list is too large to assign sort orders.
pub fn move_snippet(
    folder: &SyncFolder,
    request: &SnippetMove,
) -> Result<SnippetMoveOutcome, FoldclipError> {
    let normalized = normalize_snippet_relative_path(&request.relative_path)?;
    let catalog = scan_snippets(folder)?;
    let mut items: Vec<SnippetSummary> = catalog
        .snippets
        .into_iter()
        .map(|snippet| snippet.summary)
        .filter(|summary| summary.group_id == request.group_id)
        .collect();

    let position = items
        .iter()
        .position(|summary| summary.relative_path == normalized)
        .ok_or_else(|| {
            FoldclipError::NotFound(format!(
                "snippet {} not found in group {}",
                normalized, request.group_id
            ))
        })?;
    if position != request.from_index {
        return Err(FoldclipError::InvalidInput(format!(
            "snippet {} is at index {position}, not {}",
            normalized, request.from_index
        )));
    }
    validate_bounds(items.len(), request.from_index, request.to_index, "snippet")?;
    if request.from_index == request.to_index {
        return Ok(SnippetMoveOutcome::default());
    }

    let updates = plan_reorder(
        &mut items,
        request.from_index,
        request.to_index,
        |summary| summary.order,
        "snippet",
    )?;
    let mut outcome = SnippetMoveOutcome::default();
    for (index, update) in updates {
        if update != OrderUpdate::Keep {
            let original_path = items[index].relative_path.clone();
            let updated = update_snippet(
                folder,
                &original_path,
                &UpdateSnippetRequest {
                    title: None,
                    body: None,
                    order: update,
                    enabled: None,
                },
            )?;
            if outcome
                .written_relative_paths
                .contains(&updated.summary.relative_path)
            {
                continue;
            }
            outcome
                .written_relative_paths
                .push(updated.summary.relative_path.clone());
            if updated.summary.relative_path != original_path {
                outcome.deleted_relative_paths.push(original_path);
            }
        }
    }
    Ok(outcome)
}

/// Moves a `Snippet Group` within the reorderable group display order.
///
/// The virtual uncategorized group is fixed last and is rejected. Moving to the same index is a
/// no-op. Adjacent moves swap the two group sort orders when they differ; all other moves
/// reindex all reorderable groups from `0` in core order.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidInput`] for the uncategorized group, out-of-range indexes,
/// an index that disagrees with current core order, or too many groups to assign sort orders,
/// and [`FoldclipError::NotFound`] if `group_id` does not exist.
pub fn move_snippet_group(
    folder: &SyncFolder,
    request: &SnippetGroupMove,
) -> Result<(), FoldclipError> {
    if request.group_id == super::UNCATEGORIZED_GROUP_ID {
        return Err(FoldclipError::InvalidInput(
            "cannot reorder the virtual uncategorized group".to_owned(),
        ));
    }
    let catalog = scan_snippets(folder)?;
    let mut groups: Vec<SnippetGroup> = catalog
        .groups
        .into_iter()
        .filter(|group| group.id != super::UNCATEGORIZED_GROUP_ID)
        .collect();
    let position = groups
        .iter()
        .position(|group| group.id == request.group_id)
        .ok_or_else(|| {
            FoldclipError::NotFound(format!("snippet group not found: {}", request.group_id))
        })?;
    if position != request.from_index {
        return Err(FoldclipError::InvalidInput(format!(
            "snippet group {} is at index {position}, not {}",
            request.group_id, request.from_index
        )));
    }
    validate_bounds(
        groups.len(),
        request.from_index,
        request.to_index,
        "snippet group",
    )?;
    if request.from_index == request.to_index {
        return Ok(());
    }

    let updates = plan_reorder(
        &mut groups,
        request.from_index,
        request.to_index,
        |group| group.order,
        "snippet group",
    )?;
    for (index, update) in updates {
        if update != OrderUpdate::Keep {
            update_snippet_group(
                folder,
                &groups[index].id,
                &UpdateSnippetGroupRequest {
                    name: None,
                    order: update,
                    enabled: None,
                },
            )?;
        }
    }
    Ok(())
}

fn validate_bounds(
    len: usize,
    from_index: usize,
    to_index: usize,
    kind: &str,
) -> Result<(), FoldclipError> {
    if from_index >= len || to_index >= len {
        return Err(FoldclipError::InvalidInput(format!(
            "{kind} index out of range: from {from_index}, to {to_index}, len {len}"
        )));
    }
    Ok(())
}

/// Applies the move in place and returns the minimal order updates for each item in the final
/// list.
fn plan_reorder<T>(
    items: &mut Vec<T>,
    from_index: usize,
    to_index: usize,
    order_of: impl Fn(&T) -> i32,
    kind: &str,
) -> Result<Vec<(usize, OrderUpdate)>, FoldclipError> {
    let adjacent = from_index.abs_diff(to_index) == 1;
    let first_order = order_of(&items[from_index]);
    let second_order = order_of(&items[to_index]);
    let swapped_orders =
        (adjacent && first_order != second_order).then_some((first_order, second_order));

    let moved = items.remove(from_index);
    items.insert(to_index, moved);

    let mut updates = Vec::with_capacity(items.len());
    if let Some((first_order, second_order)) = swapped_orders {
        for (index, item) in items.iter().enumerate() {
            let desired = if index == to_index {
                second_order
            } else if index == from_index {
                first_order
            } else {
                order_of(item)
            };
            let update = order_update_for(order_of(item), desired);
            updates.push((index, update));
        }
        return Ok(updates);
    }

    for (index, item) in items.iter().enumerate() {
        let desired = i32::try_from(index).map_err(|_| {
            FoldclipError::InvalidInput(format!("too many {kind} items to assign a sort order"))
        })?;
        updates.push((index, order_update_for(order_of(item), desired)));
    }
    Ok(updates)
}

/// Maps a desired effective sort order to a minimal [`OrderUpdate`].
fn order_update_for(current: i32, desired: i32) -> OrderUpdate {
    if current == desired {
        return OrderUpdate::Keep;
    }
    if desired == DEFAULT_SORT_ORDER {
        OrderUpdate::Clear
    } else {
        OrderUpdate::Set(desired)
    }
}
