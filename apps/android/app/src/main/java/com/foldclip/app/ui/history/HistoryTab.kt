package com.foldclip.app.ui.history

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Create
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.automirrored.filled.List
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.foldclip.app.R
import com.foldclip.app.core.ClipFormatting
import com.foldclip.app.core.HistoryRow
import com.foldclip.app.core.HistoryUiState
import com.foldclip.app.platform.ThumbnailCache
import com.foldclip.app.ui.images.ThumbnailImage
import uniffi.foldclip_ffi.ClipKind
import uniffi.foldclip_ffi.ClipSummary
import uniffi.foldclip_ffi.ClipZone
import uniffi.foldclip_ffi.SnippetSummary

/** Everything a clip row can trigger; the same actions back the overview, fold groups and search. */
class ClipActions(
    val onCopyText: (ClipSummary) -> Unit,
    val onCopyImage: (ClipSummary) -> Unit,
    val onTogglePin: (ClipSummary) -> Unit,
    val onOpenPreview: (ClipSummary) -> Unit,
    val onSaveAsSnippet: (ClipSummary) -> Unit,
    val onShare: (ClipSummary) -> Unit,
    val onDelete: (ClipSummary) -> Unit,
)

@Composable
fun HistoryTab(
    state: HistoryUiState,
    thumbnails: ThumbnailCache,
    onQueryChange: (String) -> Unit,
    onToggleGroup: (UInt) -> Unit,
    onCopySnippet: (SnippetSummary) -> Unit,
    actions: ClipActions,
    modifier: Modifier = Modifier,
) {
    val rows = remember(state) { state.rows() }
    Column(modifier = modifier.fillMaxSize()) {
        HistorySearchField(
            value = state.query,
            onValueChange = onQueryChange,
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 8.dp),
        )
        LazyColumn(
            modifier = Modifier.fillMaxSize(),
            contentPadding = PaddingValues(bottom = 24.dp),
        ) {
            items(rows) { row ->
                when (row) {
                    is HistoryRow.Section -> SectionHeader(row.title, row.count)
                    is HistoryRow.Clip -> ClipRow(clip = row.clip, thumbnails = thumbnails, actions = actions)
                    is HistoryRow.Snippet -> SnippetResultRow(row.snippet, onClick = { onCopySnippet(row.snippet) })
                    is HistoryRow.Fold -> FoldGroupRow(row = row, thumbnails = thumbnails, onToggle = onToggleGroup, actions = actions)
                    is HistoryRow.Message -> MessageRow(row.text)
                }
            }
        }
    }
}

@Composable
private fun HistorySearchField(value: String, onValueChange: (String) -> Unit, modifier: Modifier = Modifier) {
    OutlinedTextField(
        value = value,
        onValueChange = onValueChange,
        modifier = modifier,
        singleLine = true,
        shape = RoundedCornerShape(28.dp),
        placeholder = { Text(stringResource(R.string.history_search_hint)) },
        leadingIcon = { Icon(Icons.Filled.Search, contentDescription = null) },
        trailingIcon = {
            if (value.isNotEmpty()) {
                IconButton(onClick = { onValueChange("") }) {
                    Icon(Icons.Filled.Close, contentDescription = stringResource(R.string.action_clear_search))
                }
            }
        },
    )
}

@Composable
private fun SectionHeader(title: String, count: UInt) {
    Text(
        text = if (count > 0u) "$title · $count" else title,
        style = MaterialTheme.typography.labelLarge,
        color = MaterialTheme.colorScheme.primary,
        modifier = Modifier
            .fillMaxWidth()
            .padding(start = 24.dp, end = 24.dp, top = 12.dp, bottom = 4.dp),
    )
}

@Composable
private fun MessageRow(text: String) {
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .padding(32.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = text,
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
fun ClipRow(
    clip: ClipSummary,
    thumbnails: ThumbnailCache,
    actions: ClipActions,
    modifier: Modifier = Modifier,
) {
    var menuExpanded by remember { mutableStateOf(false) }
    val isImage = clip.kind == ClipKind.IMAGE
    Box(modifier = modifier) {
        ListItem(
            modifier = Modifier.combinedClickable(
                onClick = { if (isImage) actions.onCopyImage(clip) else actions.onCopyText(clip) },
                onLongClick = { menuExpanded = true },
                onLongClickLabel = stringResource(R.string.history_more_actions),
            ),
            leadingContent = {
                if (isImage) {
                    ThumbnailImage(
                        thumbnailPath = clip.thumbnailPath,
                        cache = thumbnails,
                        modifier = Modifier.size(56.dp),
                        contentDescription = stringResource(R.string.history_image_clip),
                    )
                } else {
                    Icon(
                        imageVector = Icons.Filled.Create,
                        contentDescription = stringResource(R.string.history_text_clip),
                        modifier = Modifier.size(32.dp),
                        tint = MaterialTheme.colorScheme.primary,
                    )
                }
            },
            headlineContent = {
                Text(
                    text = ClipFormatting.firstLine(clip.previewText).ifEmpty {
                        stringResource(if (isImage) R.string.history_image_clip else R.string.history_empty_clip)
                    },
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            },
            supportingContent = {
                Text(
                    text = clipMetadataLabel(clip),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            },
        )
        DropdownMenu(expanded = menuExpanded, onDismissRequest = { menuExpanded = false }) {
            DropdownMenuItem(
                text = { Text(stringResource(if (clip.zone == ClipZone.PINNED) R.string.action_unpin else R.string.action_pin)) },
                onClick = {
                    menuExpanded = false
                    actions.onTogglePin(clip)
                },
            )
            DropdownMenuItem(
                text = { Text(stringResource(R.string.action_preview)) },
                onClick = {
                    menuExpanded = false
                    actions.onOpenPreview(clip)
                },
            )
            DropdownMenuItem(
                text = { Text(stringResource(R.string.action_save_as_snippet)) },
                onClick = {
                    menuExpanded = false
                    actions.onSaveAsSnippet(clip)
                },
            )
            DropdownMenuItem(
                text = { Text(stringResource(R.string.action_share)) },
                onClick = {
                    menuExpanded = false
                    actions.onShare(clip)
                },
            )
            DropdownMenuItem(
                text = {
                    Text(
                        text = stringResource(R.string.action_delete),
                        color = MaterialTheme.colorScheme.error,
                    )
                },
                onClick = {
                    menuExpanded = false
                    actions.onDelete(clip)
                },
            )
        }
    }
}

@Composable
private fun FoldGroupRow(
    row: HistoryRow.Fold,
    thumbnails: ThumbnailCache,
    onToggle: (UInt) -> Unit,
    actions: ClipActions,
) {
    Column(modifier = Modifier.fillMaxWidth()) {
        ListItem(
            modifier = Modifier.clickable { onToggle(row.group.index) },
            leadingContent = {
                Icon(
                    imageVector = if (row.expanded) Icons.Filled.KeyboardArrowUp else Icons.Filled.KeyboardArrowDown,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.primary,
                )
            },
            headlineContent = {
                Text(text = stringResource(R.string.history_fold_group, row.group.index.toInt() + 1, row.group.count.toInt()))
            },
            supportingContent = {
                Text(text = stringResource(if (row.expanded) R.string.history_fold_collapse else R.string.history_fold_expand))
            },
        )
        AnimatedVisibility(visible = row.expanded) {
            Column(modifier = Modifier.fillMaxWidth()) {
                if (row.loading) {
                    LinearProgressIndicator(modifier = Modifier.fillMaxWidth())
                }
                row.clips.forEach { clip ->
                    ClipRow(
                        clip = clip,
                        thumbnails = thumbnails,
                        actions = actions,
                        modifier = Modifier.padding(start = 16.dp),
                    )
                }
            }
        }
    }
}

@Composable
private fun SnippetResultRow(snippet: SnippetSummary, onClick: () -> Unit) {
    ListItem(
        modifier = Modifier.clickable(onClick = onClick),
        leadingContent = {
            Icon(
                imageVector = Icons.AutoMirrored.Filled.List,
                contentDescription = stringResource(R.string.snippet_result),
                modifier = Modifier.size(32.dp),
                tint = MaterialTheme.colorScheme.tertiary,
            )
        },
        headlineContent = { Text(text = snippet.title, maxLines = 1, overflow = TextOverflow.Ellipsis) },
        supportingContent = { Text(text = snippet.groupName, maxLines = 1, overflow = TextOverflow.Ellipsis) },
    )
}

private fun clipMetadata(clip: ClipSummary): List<String> = buildList {
    add(ClipFormatting.timeLabel(clip.createdAtMs))
    add(ClipFormatting.byteLabel(clip.byteSize))
    if (clip.imageWidth != null && clip.imageHeight != null) add("${clip.imageWidth}×${clip.imageHeight}")
    clip.sourceAppName?.takeIf { it.isNotBlank() }?.let { add(it) }
}

private fun clipMetadataLabel(clip: ClipSummary): String = clipMetadata(clip).joinToString(" · ")
