package com.foldclip.app.share

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExposedDropdownMenuBox
import androidx.compose.material3.ExposedDropdownMenuDefaults
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.MenuAnchorType
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.SheetValue
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.tooling.preview.Preview
import com.foldclip.app.R
import com.foldclip.app.ui.FoldclipSpacing
import com.foldclip.app.ui.FoldclipTheme
import uniffi.foldclip_ffi.SnippetGroup

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ShareReceiverSheet(
    state: ShareUiState,
    onStoreHistory: () -> Unit,
    onToggleSnippet: () -> Unit,
    onRetryGroups: () -> Unit,
    onSelectGroup: (String) -> Unit,
    onUseNewGroup: () -> Unit,
    onUseExistingGroup: () -> Unit,
    onNewGroupNameChange: (String) -> Unit,
    onSnippetTitleChange: (String) -> Unit,
    onSaveSnippet: () -> Unit,
    onDismiss: () -> Unit,
) {
    val busy by rememberUpdatedState(state.busy)
    val sheetState = rememberModalBottomSheetState(
        skipPartiallyExpanded = true,
        // Swiping is a second dismiss path next to the scrim tap; both are blocked while busy.
        confirmValueChange = { !busy || it != SheetValue.Hidden },
    )
    val groupRequiredError = stringResource(R.string.share_error_group_required)
    val groupNameRequiredError = stringResource(R.string.share_error_group_name_required)
    val fieldErrorsShownInPanel = state.mode == ShareMode.TEXT && state.snippetPanelOpen && state.groupsLoaded
    val bannerMessage = state.message?.takeUnless { message ->
        fieldErrorsShownInPanel && (message == groupRequiredError || message == groupNameRequiredError)
    }
    ModalBottomSheet(
        onDismissRequest = { if (!state.busy) onDismiss() },
        sheetState = sheetState,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = FoldclipSpacing.lg)
                .padding(bottom = FoldclipSpacing.lg),
            verticalArrangement = Arrangement.spacedBy(FoldclipSpacing.md),
        ) {
            Text(
                text = stringResource(R.string.share_sheet_title),
                style = MaterialTheme.typography.titleLarge,
            )

            when (state.mode) {
                ShareMode.TEXT -> {
                    Surface(
                        color = MaterialTheme.colorScheme.surfaceVariant,
                        shape = MaterialTheme.shapes.small,
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Text(
                            text = state.textPreview,
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 3,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.padding(FoldclipSpacing.md),
                        )
                    }
                }

                ShareMode.IMAGES -> {
                    Text(
                        text = stringResource(R.string.share_image_count, state.imageCount),
                        style = MaterialTheme.typography.bodyLarge,
                    )
                }

                ShareMode.UNSUPPORTED -> {
                    Text(
                        text = state.unsupportedMessage ?: stringResource(R.string.share_unsupported_type),
                        style = MaterialTheme.typography.bodyLarge,
                    )
                }
            }

            bannerMessage?.let { message ->
                Surface(
                    color = MaterialTheme.colorScheme.errorContainer,
                    shape = MaterialTheme.shapes.small,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text(
                        text = message,
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onErrorContainer,
                        modifier = Modifier.padding(FoldclipSpacing.md),
                    )
                }
            }

            if (state.mode == ShareMode.UNSUPPORTED) {
                Button(
                    onClick = onDismiss,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text(stringResource(R.string.share_action_close))
                }
            } else {
                if (state.busy) {
                    LinearProgressIndicator(modifier = Modifier.fillMaxWidth())
                }
                Button(
                    onClick = onStoreHistory,
                    enabled = !state.busy,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text(stringResource(R.string.share_action_store_history))
                }
                if (state.mode == ShareMode.TEXT) {
                    OutlinedButton(
                        onClick = onToggleSnippet,
                        enabled = !state.busy,
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Text(
                            stringResource(
                                if (state.snippetPanelOpen) {
                                    R.string.share_action_close_snippet
                                } else {
                                    R.string.share_action_store_snippet
                                },
                            ),
                        )
                    }
                    if (state.snippetPanelOpen) {
                        ShareSnippetPanel(
                            state = state,
                            onRetryGroups = onRetryGroups,
                            onSelectGroup = onSelectGroup,
                            onUseNewGroup = onUseNewGroup,
                            onUseExistingGroup = onUseExistingGroup,
                            onNewGroupNameChange = onNewGroupNameChange,
                            onSnippetTitleChange = onSnippetTitleChange,
                            onSaveSnippet = onSaveSnippet,
                        )
                    }
                }
                TextButton(
                    onClick = onDismiss,
                    enabled = !state.busy,
                    modifier = Modifier.align(Alignment.End),
                ) {
                    Text(stringResource(R.string.action_cancel))
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ShareSnippetPanel(
    state: ShareUiState,
    onRetryGroups: () -> Unit,
    onSelectGroup: (String) -> Unit,
    onUseNewGroup: () -> Unit,
    onUseExistingGroup: () -> Unit,
    onNewGroupNameChange: (String) -> Unit,
    onSnippetTitleChange: (String) -> Unit,
    onSaveSnippet: () -> Unit,
) {
    var menuExpanded by remember { mutableStateOf(false) }
    val selected = state.groups.firstOrNull { it.id == state.selectedGroupId }
    val creatingNew = state.creatingGroup || state.groups.isEmpty()
    val groupRequiredError = stringResource(R.string.share_error_group_required)
    val groupNameRequiredError = stringResource(R.string.share_error_group_name_required)
    val groupMissing = !creatingNew && state.message == groupRequiredError
    val nameMissing = creatingNew && state.message == groupNameRequiredError
    Column(
        modifier = Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(FoldclipSpacing.md),
    ) {
        OutlinedTextField(
            value = state.snippetTitle,
            onValueChange = onSnippetTitleChange,
            modifier = Modifier.fillMaxWidth(),
            label = { Text(stringResource(R.string.snippet_title_label)) },
            placeholder = { Text(stringResource(R.string.share_snippet_title_hint)) },
            singleLine = true,
            enabled = !state.busy,
        )
        if (state.groupsLoading) {
            Text(
                text = stringResource(R.string.share_groups_loading),
                style = MaterialTheme.typography.bodyMedium,
            )
        } else if (!state.groupsLoaded) {
            TextButton(onClick = onRetryGroups, enabled = !state.busy) {
                Text(stringResource(R.string.share_groups_retry))
            }
        } else {
            if (!creatingNew) {
                ExposedDropdownMenuBox(
                    expanded = menuExpanded,
                    onExpandedChange = { if (!state.busy) menuExpanded = it },
                ) {
                    OutlinedTextField(
                        value = selected?.name ?: stringResource(R.string.share_select_group_hint),
                        onValueChange = {},
                        readOnly = true,
                        enabled = !state.busy,
                        label = { Text(stringResource(R.string.snippet_group_label)) },
                        supportingText = if (groupMissing) {
                            { Text(groupRequiredError) }
                        } else {
                            null
                        },
                        isError = groupMissing,
                        trailingIcon = {
                            ExposedDropdownMenuDefaults.TrailingIcon(expanded = menuExpanded)
                        },
                        modifier = Modifier
                            .fillMaxWidth()
                            .menuAnchor(MenuAnchorType.PrimaryNotEditable),
                    )
                    ExposedDropdownMenu(
                        expanded = menuExpanded,
                        onDismissRequest = { menuExpanded = false },
                    ) {
                        state.groups.forEach { group ->
                            DropdownMenuItem(
                                text = { Text(group.name) },
                                onClick = {
                                    menuExpanded = false
                                    onSelectGroup(group.id)
                                },
                            )
                        }
                    }
                }
                TextButton(onClick = onUseNewGroup, enabled = !state.busy) {
                    Text(stringResource(R.string.share_new_group_action))
                }
            } else {
                OutlinedTextField(
                    value = state.newGroupName,
                    onValueChange = onNewGroupNameChange,
                    modifier = Modifier.fillMaxWidth(),
                    label = { Text(stringResource(R.string.snippet_group_name_label)) },
                    supportingText = if (nameMissing) {
                        { Text(groupNameRequiredError) }
                    } else {
                        null
                    },
                    isError = nameMissing,
                    singleLine = true,
                    enabled = !state.busy,
                )
                if (state.groups.isNotEmpty()) {
                    TextButton(onClick = onUseExistingGroup, enabled = !state.busy) {
                        Text(stringResource(R.string.share_use_existing_group_action))
                    }
                }
            }
            FilledTonalButton(
                onClick = onSaveSnippet,
                enabled = !state.busy,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text(stringResource(R.string.share_save_snippet))
            }
        }
    }
}

// ---- Previews -------------------------------------------------------------------------------

@Preview(name = "Share sheet · Snippet panel", showBackground = true)
@Composable
private fun ShareReceiverSnippetPreview() {
    FoldclipTheme(dynamicColor = false) {
        ShareReceiverSheet(
            state = ShareUiState(
                mode = ShareMode.TEXT,
                textPreview = "今天的会议纪要：发布节奏不变，下周对齐设计稿。",
                snippetPanelOpen = true,
                groups = listOf(
                    previewShareGroup(id = "work", name = "工作", order = 0),
                    previewShareGroup(id = "ideas", name = "灵感", order = 1),
                ),
                groupsLoaded = true,
                selectedGroupId = "work",
                snippetTitle = "会议纪要",
            ),
            onStoreHistory = {},
            onToggleSnippet = {},
            onRetryGroups = {},
            onSelectGroup = {},
            onUseNewGroup = {},
            onUseExistingGroup = {},
            onNewGroupNameChange = {},
            onSnippetTitleChange = {},
            onSaveSnippet = {},
            onDismiss = {},
        )
    }
}

private fun previewShareGroup(id: String, name: String, order: Int): SnippetGroup = SnippetGroup(
    id = id,
    name = name,
    dirName = id,
    order = order,
    enabled = true,
    snippetCount = 0u,
)
