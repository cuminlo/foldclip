package com.foldclip.app.ui.history

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExposedDropdownMenuBox
import androidx.compose.material3.ExposedDropdownMenuDefaults
import androidx.compose.material3.MenuAnchorType
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.tooling.preview.Preview
import com.foldclip.app.R
import com.foldclip.app.SaveAsSnippetState
import com.foldclip.app.ui.FoldclipSpacing
import com.foldclip.app.ui.FoldclipTheme
import uniffi.foldclip_ffi.ClipKind
import uniffi.foldclip_ffi.ClipSummary
import uniffi.foldclip_ffi.ClipZone
import uniffi.foldclip_ffi.SnippetGroup

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SaveAsSnippetDialog(
    state: SaveAsSnippetState,
    groups: List<SnippetGroup>,
    onGroupChange: (String) -> Unit,
    onTitleChange: (String) -> Unit,
    onConfirm: () -> Unit,
    onDismiss: () -> Unit,
) {
    var dropdownExpanded by remember { mutableStateOf(false) }
    val selected = groups.firstOrNull { it.id == state.groupId } ?: groups.firstOrNull()
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.action_save_as_snippet)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(FoldclipSpacing.md)) {
                ExposedDropdownMenuBox(
                    expanded = dropdownExpanded,
                    onExpandedChange = { dropdownExpanded = it },
                ) {
                    OutlinedTextField(
                        value = selected?.name ?: stringResource(R.string.snippet_group_none),
                        onValueChange = {},
                        readOnly = true,
                        modifier = Modifier
                            .fillMaxWidth()
                            .menuAnchor(MenuAnchorType.PrimaryNotEditable),
                        label = { Text(stringResource(R.string.snippet_group_label)) },
                        trailingIcon = { ExposedDropdownMenuDefaults.TrailingIcon(expanded = dropdownExpanded) },
                    )
                    ExposedDropdownMenu(
                        expanded = dropdownExpanded,
                        onDismissRequest = { dropdownExpanded = false },
                    ) {
                        groups.forEach { group ->
                            DropdownMenuItem(
                                text = { Text(group.name) },
                                onClick = {
                                    dropdownExpanded = false
                                    onGroupChange(group.id)
                                },
                            )
                        }
                    }
                }
                OutlinedTextField(
                    value = state.title,
                    onValueChange = onTitleChange,
                    modifier = Modifier.fillMaxWidth(),
                    label = { Text(stringResource(R.string.snippet_title_label)) },
                    supportingText = { Text(stringResource(R.string.snippet_title_placeholder_hint)) },
                    singleLine = true,
                )
            }
        },
        confirmButton = {
            TextButton(onClick = onConfirm) { Text(stringResource(R.string.action_save)) }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text(stringResource(R.string.action_cancel)) }
        },
    )
}

// ---- Previews -------------------------------------------------------------------------------

@Preview(name = "Save as snippet", showBackground = true)
@Composable
private fun SaveAsSnippetDialogPreview() {
    FoldclipTheme(dynamicColor = false) {
        SaveAsSnippetDialog(
            state = SaveAsSnippetState(clip = previewClip(), groupId = "work"),
            groups = listOf(
                previewGroup(id = "work", name = "工作", order = 0),
                previewGroup(id = "ideas", name = "灵感", order = 1),
            ),
            onGroupChange = {},
            onTitleChange = {},
            onConfirm = {},
            onDismiss = {},
        )
    }
}

private fun previewClip(): ClipSummary = ClipSummary(
    id = "preview-clip",
    zone = ClipZone.HISTORY,
    kind = ClipKind.TEXT,
    hash = "hash-preview",
    createdAtMs = 1_000L,
    previewText = "今天的会议纪要：发布节奏不变，下周对齐设计稿。",
    byteSize = 42uL,
    relativePath = "2026/01/01/preview.md",
    sourceApp = null,
    sourceAppName = null,
    device = null,
    imageWidth = null,
    imageHeight = null,
    thumbnailPath = null,
    fileCount = null,
    firstFilePath = null,
)

private fun previewGroup(id: String, name: String, order: Int): SnippetGroup = SnippetGroup(
    id = id,
    name = name,
    dirName = id,
    order = order,
    enabled = true,
    snippetCount = 0u,
)
