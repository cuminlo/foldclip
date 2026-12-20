package com.foldclip.app.ui.history

import android.content.res.Configuration
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Share
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.tooling.preview.Preview
import com.foldclip.app.R
import com.foldclip.app.core.ClipFormatting
import com.foldclip.app.core.Formats
import com.foldclip.app.core.HistoryRow
import com.foldclip.app.core.HistoryUiState
import com.foldclip.app.platform.ThumbnailCache
import com.foldclip.app.ui.EmptyState
import com.foldclip.app.ui.ErrorState
import com.foldclip.app.ui.FoldclipSearchField
import com.foldclip.app.ui.FoldclipSizes
import com.foldclip.app.ui.FoldclipSpacing
import com.foldclip.app.ui.FoldclipTheme
import com.foldclip.app.ui.LoadingState
import com.foldclip.app.ui.MenuIcon
import com.foldclip.app.ui.SectionHeader
import com.foldclip.app.ui.icons.FoldclipIcons
import com.foldclip.app.ui.images.ThumbnailImage
import com.foldclip.app.ui.tabular
import uniffi.foldclip_ffi.ClipKind
import uniffi.foldclip_ffi.ClipSummary
import uniffi.foldclip_ffi.ClipZone
import uniffi.foldclip_ffi.FoldGroup
import uniffi.foldclip_ffi.HistoryOverview
import uniffi.foldclip_ffi.SearchResults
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

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun HistoryTab(
    state: HistoryUiState,
    thumbnails: ThumbnailCache,
    onQueryChange: (String) -> Unit,
    onToggleGroup: (UInt) -> Unit,
    onCopySnippet: (SnippetSummary) -> Unit,
    actions: ClipActions,
    onRetry: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val rows = remember(state) { state.rows() }
    Column(modifier = modifier.fillMaxSize()) {
        TopAppBar(title = { Text(stringResource(R.string.tab_history)) })
        FoldclipSearchField(
            value = state.query,
            onValueChange = onQueryChange,
            placeholder = stringResource(R.string.history_search_hint),
            modifier = Modifier.padding(horizontal = FoldclipSpacing.md, vertical = FoldclipSpacing.sm),
        )
        Column(
            modifier = Modifier
                .fillMaxSize()
                .verticalScroll(rememberScrollState())
                .padding(bottom = FoldclipSpacing.lg),
        ) {
            // A fold-group failure leaves the list intact; only a failed first load or search replaces it.
            val error = state.error
            if (error != null && (state.overview == null || state.isSearching && state.searchResults == null)) {
                ErrorState(message = error, onRetry = onRetry)
            } else if (state.overview == null && !state.isSearching) {
                LoadingState()
            }
            rows.forEach { row ->
                when (row) {
                    is HistoryRow.Section -> SectionHeader(
                        title = stringResource(row.title),
                        trailing = {
                            if (row.count > 0u) {
                                Text(
                                    text = row.count.toString(),
                                    style = MaterialTheme.typography.labelLarge.tabular(),
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                        },
                    )
                    is HistoryRow.Clip -> ClipRow(clip = row.clip, thumbnails = thumbnails, actions = actions)
                    is HistoryRow.Snippet -> SnippetResultRow(row.snippet, onClick = { onCopySnippet(row.snippet) })
                    is HistoryRow.Fold -> FoldGroupRow(row = row, thumbnails = thumbnails, onToggle = onToggleGroup, actions = actions)
                    is HistoryRow.Empty -> if (state.isSearching) {
                        EmptyState(icon = Icons.Filled.Search, title = stringResource(row.title))
                    } else {
                        EmptyState(
                            icon = FoldclipIcons.ContentPaste,
                            title = stringResource(row.title),
                            supporting = stringResource(R.string.history_empty_supporting),
                        )
                    }
                }
            }
        }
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
                        modifier = Modifier.size(FoldclipSizes.thumbnailWell),
                        contentDescription = stringResource(R.string.history_image_clip),
                    )
                } else {
                    Box(
                        modifier = Modifier
                            .size(FoldclipSizes.thumbnailWell)
                            .clip(MaterialTheme.shapes.small)
                            .background(MaterialTheme.colorScheme.surfaceContainerHighest),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(
                            imageVector = FoldclipIcons.Description,
                            contentDescription = null,
                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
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
                    style = MaterialTheme.typography.bodySmall.tabular(),
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            },
        )
        DropdownMenu(expanded = menuExpanded, onDismissRequest = { menuExpanded = false }) {
            DropdownMenuItem(
                text = { Text(stringResource(if (clip.zone == ClipZone.PINNED) R.string.action_unpin else R.string.action_pin)) },
                leadingIcon = { MenuIcon(FoldclipIcons.PushPin) },
                onClick = {
                    menuExpanded = false
                    actions.onTogglePin(clip)
                },
            )
            DropdownMenuItem(
                text = { Text(stringResource(R.string.action_preview)) },
                leadingIcon = { MenuIcon(FoldclipIcons.Visibility) },
                onClick = {
                    menuExpanded = false
                    actions.onOpenPreview(clip)
                },
            )
            DropdownMenuItem(
                text = { Text(stringResource(R.string.action_save_as_snippet)) },
                leadingIcon = { MenuIcon(FoldclipIcons.Bookmark) },
                onClick = {
                    menuExpanded = false
                    actions.onSaveAsSnippet(clip)
                },
            )
            DropdownMenuItem(
                text = { Text(stringResource(R.string.action_share)) },
                leadingIcon = { MenuIcon(Icons.Filled.Share) },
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
                leadingIcon = { MenuIcon(Icons.Filled.Delete, tint = MaterialTheme.colorScheme.error) },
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
                    imageVector = if (row.expanded) FoldclipIcons.ExpandLess else FoldclipIcons.ExpandMore,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.primary,
                )
            },
            headlineContent = {
                Text(
                    text = stringResource(R.string.history_fold_group, row.group.index.toInt() + 1, row.group.count.toInt()),
                    style = MaterialTheme.typography.bodyLarge.tabular(),
                )
            },
            supportingContent = {
                Text(
                    text = stringResource(if (row.expanded) R.string.history_fold_collapse else R.string.history_fold_expand),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            },
        )
        if (row.expanded && row.loading) {
            LinearProgressIndicator(modifier = Modifier.fillMaxWidth())
        }
    }
}

@Composable
private fun SnippetResultRow(snippet: SnippetSummary, onClick: () -> Unit) {
    ListItem(
        modifier = Modifier.clickable(onClick = onClick),
        leadingContent = {
            // Same leading column as clip rows so mixed search results line up.
            Box(
                modifier = Modifier
                    .size(FoldclipSizes.thumbnailWell)
                    .clip(MaterialTheme.shapes.small)
                    .background(MaterialTheme.colorScheme.surfaceContainerHighest),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = FoldclipIcons.Bookmark,
                    contentDescription = stringResource(R.string.snippet_result),
                    tint = MaterialTheme.colorScheme.tertiary,
                )
            }
        },
        headlineContent = { Text(text = snippet.title, maxLines = 1, overflow = TextOverflow.Ellipsis) },
        supportingContent = {
            Text(
                text = snippet.groupName,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        },
    )
}

private fun clipMetadata(clip: ClipSummary): List<String> = buildList {
    add(Formats.timestamp(clip.createdAtMs))
    add(Formats.fileSize(clip.byteSize))
    if (clip.imageWidth != null && clip.imageHeight != null) add("${clip.imageWidth}×${clip.imageHeight}")
    clip.sourceAppName?.takeIf { it.isNotBlank() }?.let { add(it) }
}

private fun clipMetadataLabel(clip: ClipSummary): String = clipMetadata(clip).joinToString(" · ")

// ---- Previews --------------------------------------------------------------------------------

private fun previewClip(id: String, zone: ClipZone = ClipZone.HISTORY, kind: ClipKind = ClipKind.TEXT): ClipSummary = ClipSummary(
    id = id,
    zone = zone,
    kind = kind,
    hash = "hash-$id",
    createdAtMs = 1_000L,
    previewText = "Clipped text $id",
    byteSize = 16uL,
    relativePath = "2026/01/01/$id.md",
    sourceApp = null,
    sourceAppName = null,
    device = null,
    imageWidth = null,
    imageHeight = null,
    thumbnailPath = null,
    fileCount = null,
    firstFilePath = null,
)

private fun previewClipActions(): ClipActions = ClipActions(
    onCopyText = {},
    onCopyImage = {},
    onTogglePin = {},
    onOpenPreview = {},
    onSaveAsSnippet = {},
    onShare = {},
    onDelete = {},
)

/** Never decodes: image clips render the thumbnail placeholder. */
private fun previewThumbnails(): ThumbnailCache = ThumbnailCache(loader = { _, _ -> null })

private fun previewOverviewState(): HistoryUiState {
    val fold = FoldGroup(index = 0u, startRank = 4u, endRank = 13u, count = 10u)
    return HistoryUiState(
        overview = HistoryOverview(
            pinned = listOf(previewClip("p1", zone = ClipZone.PINNED)),
            visibleHistory = listOf(previewClip("r1"), previewClip("r2", kind = ClipKind.IMAGE), previewClip("r3")),
            foldGroups = listOf(fold),
            totalHistoryCount = 13u,
        ),
        expandedGroups = setOf(fold.index),
        groupClips = mapOf(fold.index to listOf(previewClip("g0"))),
    )
}

@Preview(name = "History · Content", showBackground = true)
@Composable
private fun HistoryContentPreview() {
    FoldclipTheme(dynamicColor = false) {
        HistoryTab(
            state = previewOverviewState(),
            thumbnails = previewThumbnails(),
            onQueryChange = {},
            onToggleGroup = {},
            onRetry = {},
            onCopySnippet = {},
            actions = previewClipActions(),
        )
    }
}

@Preview(name = "History · Empty", showBackground = true)
@Composable
private fun HistoryEmptyPreview() {
    FoldclipTheme(dynamicColor = false) {
        HistoryTab(
            state = HistoryUiState(
                overview = HistoryOverview(pinned = emptyList(), visibleHistory = emptyList(), foldGroups = emptyList(), totalHistoryCount = 0u),
            ),
            thumbnails = previewThumbnails(),
            onQueryChange = {},
            onToggleGroup = {},
            onRetry = {},
            onCopySnippet = {},
            actions = previewClipActions(),
        )
    }
}

@Preview(name = "History · Search empty (dark)", showBackground = true, uiMode = Configuration.UI_MODE_NIGHT_YES)
@Composable
private fun HistorySearchEmptyPreview() {
    FoldclipTheme(dynamicColor = false) {
        HistoryTab(
            state = HistoryUiState(query = "zzz", searchResults = SearchResults(clips = emptyList(), snippets = emptyList())),
            thumbnails = previewThumbnails(),
            onQueryChange = {},
            onToggleGroup = {},
            onRetry = {},
            onCopySnippet = {},
            actions = previewClipActions(),
        )
    }
}
