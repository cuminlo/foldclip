package com.foldclip.app.ui.snippets

import android.content.res.Configuration
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.tooling.preview.Preview
import com.foldclip.app.R
import com.foldclip.app.core.SnippetRow
import com.foldclip.app.core.SnippetsUiState
import com.foldclip.app.core.UNCATEGORIZED_GROUP_ID
import com.foldclip.app.ui.ActionRow
import com.foldclip.app.ui.EmptyState
import com.foldclip.app.ui.ErrorState
import com.foldclip.app.ui.FoldclipSearchField
import com.foldclip.app.ui.FoldclipSizes
import com.foldclip.app.ui.MenuIcon
import com.foldclip.app.ui.FoldclipSpacing
import com.foldclip.app.ui.FoldclipTheme
import com.foldclip.app.ui.LoadingState
import com.foldclip.app.ui.icons.FoldclipIcons
import com.foldclip.app.ui.tabular
import uniffi.foldclip_ffi.SnippetGroup
import uniffi.foldclip_ffi.SnippetSummary

/** Everything the Snippets tab can trigger. */
class SnippetActions(
    val onCopy: (SnippetSummary) -> Unit,
    val onEdit: (SnippetSummary) -> Unit,
    val onToggleEnabled: (SnippetSummary, Boolean) -> Unit,
    val onMove: (SnippetSummary, up: Boolean) -> Unit,
    val onDelete: (SnippetSummary) -> Unit,
    val onAddSnippet: (groupId: String) -> Unit,
    val onRenameGroup: (SnippetGroup) -> Unit,
    val onToggleGroup: (SnippetGroup, Boolean) -> Unit,
    val onMoveGroup: (SnippetGroup, up: Boolean) -> Unit,
    val onDeleteGroup: (SnippetGroup) -> Unit,
    val onAddGroup: () -> Unit,
)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SnippetsTab(
    state: SnippetsUiState,
    onQueryChange: (String) -> Unit,
    onToggleGroup: (String) -> Unit,
    actions: SnippetActions,
    onRetry: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val rows = remember(state) { state.rows() }
    val showAddRow = !state.isSearching
    Column(modifier = modifier.fillMaxSize()) {
        TopAppBar(
            title = { Text(stringResource(R.string.tab_snippets)) },
            actions = {
                IconButton(onClick = actions.onAddGroup) {
                    Icon(Icons.Filled.Add, contentDescription = stringResource(R.string.snippets_new_group))
                }
            },
        )
        FoldclipSearchField(
            value = state.query,
            onValueChange = onQueryChange,
            placeholder = stringResource(R.string.snippets_search_hint),
            modifier = Modifier.padding(horizontal = FoldclipSpacing.md, vertical = FoldclipSpacing.sm),
        )
        if (state.conflictCount > 0) {
            ConflictBanner(count = state.conflictCount)
        }
        Column(
            modifier = Modifier
                .fillMaxSize()
                .verticalScroll(rememberScrollState())
                .padding(bottom = FoldclipSpacing.lg),
        ) {
            val error = state.error
            when {
                error != null && !state.loading && (state.groups.isEmpty() || state.isSearching && state.searchResults == null) ->
                    ErrorState(message = error, onRetry = onRetry)
                state.groups.isEmpty() && state.loading -> LoadingState()
                state.groups.isEmpty() -> EmptyState(
                    icon = FoldclipIcons.Bookmark,
                    title = stringResource(R.string.snippets_empty_title),
                    supporting = stringResource(R.string.snippets_empty_supporting),
                )
                else -> rows.forEachIndexed { index, row ->
                    // Items always follow their group header, so a non-item row ends the group.
                    val lastOfGroup = rows.getOrNull(index + 1) !is SnippetRow.Item
                    when (row) {
                        is SnippetRow.Group -> {
                            GroupHeader(row = row, onToggle = { onToggleGroup(row.group.id) }, actions = actions)
                            if (lastOfGroup && showAddRow && !row.collapsed) AddSnippetRow(row.group.id, actions)
                        }
                        is SnippetRow.Item -> {
                            SnippetItemRow(row = row, actions = actions)
                            if (lastOfGroup && showAddRow) AddSnippetRow(row.groupId, actions)
                        }
                        is SnippetRow.Empty -> EmptyState(icon = Icons.Filled.Search, title = stringResource(row.title))
                    }
                }
            }
        }
    }
}

@Composable
private fun ConflictBanner(count: Int) {
    Surface(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = FoldclipSpacing.md, vertical = FoldclipSpacing.sm),
        shape = MaterialTheme.shapes.small,
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
    ) {
        Row(
            modifier = Modifier.padding(FoldclipSpacing.sm),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(FoldclipSpacing.sm),
        ) {
            Icon(
                imageVector = Icons.Filled.Warning,
                contentDescription = null,
                modifier = Modifier.size(FoldclipSizes.inlineProgress),
                tint = MaterialTheme.colorScheme.error,
            )
            Text(
                text = stringResource(R.string.snippets_conflict_banner, count),
                style = MaterialTheme.typography.bodyMedium,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
private fun GroupHeader(row: SnippetRow.Group, onToggle: () -> Unit, actions: SnippetActions) {
    val group = row.group
    val uncategorized = group.id == UNCATEGORIZED_GROUP_ID
    var menuExpanded by remember { mutableStateOf(false) }
    ListItem(
        modifier = Modifier.clickable { onToggle() },
        leadingContent = {
            Icon(
                imageVector = if (row.collapsed) FoldclipIcons.ExpandMore else FoldclipIcons.ExpandLess,
                contentDescription = stringResource(if (row.collapsed) R.string.snippets_group_expand else R.string.snippets_group_collapse),
            )
        },
        headlineContent = {
            Text(
                text = if (uncategorized) stringResource(R.string.snippets_uncategorized) else group.name,
                style = MaterialTheme.typography.titleMedium,
            )
        },
        supportingContent = {
            Text(
                text = stringResource(R.string.snippets_group_count, row.count),
                style = MaterialTheme.typography.bodySmall.tabular(),
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        },
        trailingContent = {
            if (!uncategorized) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Switch(checked = group.enabled, onCheckedChange = { actions.onToggleGroup(group, it) })
                    Box {
                        IconButton(onClick = { menuExpanded = true }) {
                            Icon(Icons.Filled.MoreVert, contentDescription = stringResource(R.string.snippets_group_actions))
                        }
                        DropdownMenu(expanded = menuExpanded, onDismissRequest = { menuExpanded = false }) {
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.action_rename)) },
                                leadingIcon = { MenuIcon(Icons.Filled.Edit) },
                                onClick = {
                                    menuExpanded = false
                                    actions.onRenameGroup(group)
                                },
                            )
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.action_move_up)) },
                                leadingIcon = { MenuIcon(Icons.Filled.KeyboardArrowUp) },
                                onClick = {
                                    menuExpanded = false
                                    actions.onMoveGroup(group, true)
                                },
                                enabled = row.position > 0,
                            )
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.action_move_down)) },
                                leadingIcon = { MenuIcon(Icons.Filled.KeyboardArrowDown) },
                                onClick = {
                                    menuExpanded = false
                                    actions.onMoveGroup(group, false)
                                },
                                enabled = row.position >= 0 && row.position < row.groupCount - 1,
                            )
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.action_delete), color = MaterialTheme.colorScheme.error) },
                                leadingIcon = { MenuIcon(Icons.Filled.Delete, tint = MaterialTheme.colorScheme.error) },
                                onClick = {
                                    menuExpanded = false
                                    actions.onDeleteGroup(group)
                                },
                            )
                        }
                    }
                }
            }
        },
    )
}

/** Last row of an expanded group; the virtual uncategorized bucket is not a creation target. */
@Composable
private fun AddSnippetRow(groupId: String, actions: SnippetActions) {
    if (groupId == UNCATEGORIZED_GROUP_ID) return
    ActionRow(
        icon = Icons.Filled.Add,
        headline = stringResource(R.string.snippets_new_snippet),
        onClick = { actions.onAddSnippet(groupId) },
    )
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun SnippetItemRow(row: SnippetRow.Item, actions: SnippetActions, modifier: Modifier = Modifier) {
    val summary = row.snippet
    var menuExpanded by remember { mutableStateOf(false) }
    ListItem(
        modifier = modifier.combinedClickable(
            onClick = { actions.onCopy(summary) },
            onLongClick = { menuExpanded = true },
            onLongClickLabel = stringResource(R.string.snippets_item_actions),
        ),
        leadingContent = {
            // Bookmark = saved text; the pencil would promise an edit, but the row copies.
            Box(
                modifier = Modifier
                    .size(FoldclipSizes.thumbnailWell)
                    .clip(MaterialTheme.shapes.small)
                    .background(MaterialTheme.colorScheme.surfaceContainerHighest),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = FoldclipIcons.Bookmark,
                    contentDescription = null,
                    tint = if (summary.enabled) MaterialTheme.colorScheme.tertiary else MaterialTheme.colorScheme.outline,
                )
            }
        },
        headlineContent = {
            Text(
                text = summary.title,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                textDecoration = if (summary.enabled) null else TextDecoration.LineThrough,
            )
        },
        supportingContent = {
            Text(
                text = summary.relativePath,
                style = MaterialTheme.typography.bodySmall,
                fontFamily = FontFamily.Monospace,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        },
        trailingContent = {
            Row(verticalAlignment = Alignment.CenterVertically) {
                if (row.hasConflict) {
                    Icon(
                        imageVector = Icons.Filled.Warning,
                        contentDescription = stringResource(R.string.snippets_conflict),
                        tint = MaterialTheme.colorScheme.error,
                    )
                }
                Switch(checked = summary.enabled, onCheckedChange = { actions.onToggleEnabled(summary, it) })
                Box {
                    IconButton(onClick = { menuExpanded = true }) {
                        Icon(Icons.Filled.MoreVert, contentDescription = stringResource(R.string.snippets_item_actions))
                    }
                    DropdownMenu(expanded = menuExpanded, onDismissRequest = { menuExpanded = false }) {
                        DropdownMenuItem(
                            text = { Text(stringResource(R.string.action_edit)) },
                            leadingIcon = { MenuIcon(Icons.Filled.Edit) },
                            onClick = {
                                menuExpanded = false
                                actions.onEdit(summary)
                            },
                        )
                        DropdownMenuItem(
                            text = { Text(stringResource(R.string.action_move_up)) },
                            leadingIcon = { MenuIcon(Icons.Filled.KeyboardArrowUp) },
                            onClick = {
                                menuExpanded = false
                                actions.onMove(summary, true)
                            },
                            enabled = row.position > 0,
                        )
                        DropdownMenuItem(
                            text = { Text(stringResource(R.string.action_move_down)) },
                            leadingIcon = { MenuIcon(Icons.Filled.KeyboardArrowDown) },
                            onClick = {
                                menuExpanded = false
                                actions.onMove(summary, false)
                            },
                            enabled = row.position in 0 until row.groupSize - 1,
                        )
                        DropdownMenuItem(
                            text = { Text(stringResource(R.string.action_delete), color = MaterialTheme.colorScheme.error) },
                            leadingIcon = { MenuIcon(Icons.Filled.Delete, tint = MaterialTheme.colorScheme.error) },
                            onClick = {
                                menuExpanded = false
                                actions.onDelete(summary)
                            },
                        )
                    }
                }
            }
        },
    )
}

// ---- Previews --------------------------------------------------------------------------------

private fun previewSnippet(id: String, groupId: String, title: String, enabled: Boolean = true, hasConflict: Boolean = false): SnippetSummary = SnippetSummary(
    id = id,
    groupId = groupId,
    groupName = groupId,
    title = title,
    order = 0,
    enabled = enabled,
    relativePath = "snippets/$id.md",
    hasConflict = hasConflict,
)

private fun previewGroup(id: String, name: String, order: Int): SnippetGroup = SnippetGroup(
    id = id,
    name = name,
    dirName = id,
    order = order,
    enabled = true,
    snippetCount = 0u,
)

private fun previewSnippetActions(): SnippetActions = SnippetActions(
    onCopy = {},
    onEdit = {},
    onToggleEnabled = { _, _ -> },
    onMove = { _, _ -> },
    onDelete = {},
    onAddSnippet = {},
    onRenameGroup = {},
    onToggleGroup = { _, _ -> },
    onMoveGroup = { _, _ -> },
    onDeleteGroup = {},
    onAddGroup = {},
)

private fun previewGroupsState(): SnippetsUiState {
    val work = previewGroup("work", "Work", order = 0)
    val personal = previewGroup("personal", "Personal", order = 1)
    return SnippetsUiState(
        groups = listOf(work, personal),
        snippets = listOf(
            previewSnippet("a", work.id, "Shipping address"),
            previewSnippet("b", work.id, "Support reply", enabled = false, hasConflict = true),
            previewSnippet("c", personal.id, "Wi-Fi password"),
        ),
        collapsedGroups = setOf(personal.id),
    )
}

@Preview(name = "Snippets · Groups", showBackground = true)
@Composable
private fun SnippetsGroupsPreview() {
    FoldclipTheme(dynamicColor = false) {
        SnippetsTab(state = previewGroupsState(), onQueryChange = {}, onToggleGroup = {}, onRetry = {}, actions = previewSnippetActions())
    }
}

@Preview(name = "Snippets · Empty (dark)", showBackground = true, uiMode = Configuration.UI_MODE_NIGHT_YES)
@Composable
private fun SnippetsEmptyPreview() {
    FoldclipTheme(dynamicColor = false) {
        SnippetsTab(state = SnippetsUiState(), onQueryChange = {}, onToggleGroup = {}, onRetry = {}, actions = previewSnippetActions())
    }
}
