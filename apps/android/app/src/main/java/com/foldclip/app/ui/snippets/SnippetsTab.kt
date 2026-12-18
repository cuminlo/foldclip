package com.foldclip.app.ui.snippets

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.foldclip.app.R
import com.foldclip.app.core.ClipFormatting
import com.foldclip.app.core.Reordering
import com.foldclip.app.core.SnippetRow
import com.foldclip.app.core.SnippetsUiState
import uniffi.foldclip_ffi.Snippet
import uniffi.foldclip_ffi.SnippetGroup
import uniffi.foldclip_ffi.SnippetSummary

/** Everything the Snippets tab can trigger. */
class SnippetActions(
    val onCopy: (Snippet) -> Unit,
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

@Composable
fun SnippetsTab(
    state: SnippetsUiState,
    onQueryChange: (String) -> Unit,
    onToggleGroup: (String) -> Unit,
    actions: SnippetActions,
    modifier: Modifier = Modifier,
) {
    val rows = remember(state) { state.rows() }
    Column(modifier = modifier.fillMaxSize()) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            OutlinedTextField(
                value = state.query,
                onValueChange = onQueryChange,
                modifier = Modifier.weight(1f),
                singleLine = true,
                shape = RoundedCornerShape(28.dp),
                placeholder = { Text(stringResource(R.string.snippets_search_hint)) },
                leadingIcon = { Icon(Icons.Filled.Search, contentDescription = null) },
                trailingIcon = {
                    if (state.query.isNotEmpty()) {
                        IconButton(onClick = { onQueryChange("") }) {
                            Icon(Icons.Filled.Close, contentDescription = stringResource(R.string.action_clear_search))
                        }
                    }
                },
            )
            IconButton(onClick = actions.onAddGroup) {
                Icon(Icons.Filled.Add, contentDescription = stringResource(R.string.snippets_new_group))
            }
        }
        if (state.conflictCount > 0) {
            ConflictBanner(count = state.conflictCount)
        }
        LazyColumn(
            modifier = Modifier.fillMaxSize(),
            contentPadding = PaddingValues(start = 16.dp, end = 16.dp, bottom = 24.dp),
        ) {
            items(rows) { row ->
                when (row) {
                    is SnippetRow.Message -> MessageRow(row.text)
                    is SnippetRow.Group -> GroupHeader(row = row, onToggle = { onToggleGroup(row.group.id) }, actions = actions)
                    is SnippetRow.Item -> SnippetItemRow(row = row, actions = actions, modifier = Modifier.padding(start = 8.dp, end = 8.dp))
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
            .padding(horizontal = 16.dp, vertical = 4.dp),
        shape = RoundedCornerShape(12.dp),
        color = MaterialTheme.colorScheme.errorContainer,
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Icon(Icons.Filled.Warning, contentDescription = null, tint = MaterialTheme.colorScheme.onErrorContainer)
            Text(
                text = stringResource(R.string.snippets_conflict_banner, count),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onErrorContainer,
            )
        }
    }
}

@Composable
private fun MessageRow(text: String) {
    Text(
        text = text,
        style = MaterialTheme.typography.bodyMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier
            .fillMaxWidth()
            .padding(32.dp),
    )
}

@Composable
private fun GroupHeader(row: SnippetRow.Group, onToggle: () -> Unit, actions: SnippetActions) {
    val group = row.group
    val uncategorized = group.id == Reordering.UNCATEGORIZED_GROUP_ID
    var menuExpanded by remember { mutableStateOf(false) }
    Surface(
        modifier = Modifier
            .fillMaxWidth()
            .padding(top = 12.dp),
        shape = RoundedCornerShape(topStart = 16.dp, topEnd = 16.dp),
        color = MaterialTheme.colorScheme.surfaceVariant,
    ) {
        Column(modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp)) {
            Row(modifier = Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Icon(
                    imageVector = if (row.collapsed) Icons.Filled.KeyboardArrowDown else Icons.Filled.KeyboardArrowUp,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Text(
                    text = if (uncategorized) stringResource(R.string.snippets_uncategorized) else group.name,
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier
                        .weight(1f)
                        .clickable(onClick = onToggle)
                        .padding(vertical = 8.dp),
                )
                if (!uncategorized) {
                    Switch(checked = group.enabled, onCheckedChange = { actions.onToggleGroup(group, it) })
                    Box {
                        IconButton(onClick = { menuExpanded = true }) {
                            Icon(Icons.Filled.MoreVert, contentDescription = stringResource(R.string.history_more_actions))
                        }
                        DropdownMenu(expanded = menuExpanded, onDismissRequest = { menuExpanded = false }) {
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.action_rename)) },
                                onClick = {
                                    menuExpanded = false
                                    actions.onRenameGroup(group)
                                },
                            )
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.action_move_up)) },
                                onClick = {
                                    menuExpanded = false
                                    actions.onMoveGroup(group, true)
                                },
                            )
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.action_move_down)) },
                                onClick = {
                                    menuExpanded = false
                                    actions.onMoveGroup(group, false)
                                },
                            )
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.action_delete), color = MaterialTheme.colorScheme.error) },
                                onClick = {
                                    menuExpanded = false
                                    actions.onDeleteGroup(group)
                                },
                            )
                        }
                    }
                }
            }
            if (!row.collapsed && !uncategorized) {
                TextButton(onClick = { actions.onAddSnippet(group.id) }) {
                    Icon(Icons.Filled.Add, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(modifier = Modifier.size(4.dp))
                    Text(stringResource(R.string.snippets_new_snippet))
                }
            }
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun SnippetItemRow(row: SnippetRow.Item, actions: SnippetActions, modifier: Modifier = Modifier) {
    val snippet = row.snippet
    val summary = snippet.summary
    var menuExpanded by remember { mutableStateOf(false) }
    Box(modifier = modifier) {
        ListItem(
            modifier = Modifier.combinedClickable(
                onClick = { actions.onCopy(snippet) },
                onLongClick = { menuExpanded = true },
                onLongClickLabel = stringResource(R.string.history_more_actions),
            ),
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
                    text = ClipFormatting.firstLine(snippet.body, 140).ifEmpty { stringResource(R.string.snippets_empty_body) },
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            },
            leadingContent = {
                Icon(
                    imageVector = Icons.Filled.Edit,
                    contentDescription = null,
                    tint = if (summary.enabled) MaterialTheme.colorScheme.tertiary else MaterialTheme.colorScheme.outline,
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
                }
            },
        )
        DropdownMenu(expanded = menuExpanded, onDismissRequest = { menuExpanded = false }) {
            DropdownMenuItem(
                text = { Text(stringResource(R.string.action_edit)) },
                onClick = {
                    menuExpanded = false
                    actions.onEdit(summary)
                },
            )
            DropdownMenuItem(
                text = { Text(stringResource(R.string.action_move_up)) },
                onClick = {
                    menuExpanded = false
                    actions.onMove(summary, true)
                },
                enabled = row.position > 0,
            )
            DropdownMenuItem(
                text = { Text(stringResource(R.string.action_move_down)) },
                onClick = {
                    menuExpanded = false
                    actions.onMove(summary, false)
                },
                enabled = row.position in 0 until row.groupSize - 1,
            )
            DropdownMenuItem(
                text = { Text(stringResource(R.string.action_delete), color = MaterialTheme.colorScheme.error) },
                onClick = {
                    menuExpanded = false
                    actions.onDelete(summary)
                },
            )
        }
    }
}
