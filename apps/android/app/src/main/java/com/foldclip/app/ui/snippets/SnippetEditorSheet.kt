package com.foldclip.app.ui.snippets

import android.content.res.Configuration
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.tooling.preview.Preview
import com.foldclip.app.R
import com.foldclip.app.SnippetEditorState
import com.foldclip.app.ui.FoldclipSpacing
import com.foldclip.app.ui.FoldclipTheme

/** Create/edit form for one snippet; field errors stay on the field they belong to. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SnippetEditorSheet(
    state: SnippetEditorState,
    groupName: String,
    onTitleChange: (String) -> Unit,
    onBodyChange: (String) -> Unit,
    onEnabledChange: (Boolean) -> Unit,
    onSave: () -> Unit,
    onDismiss: () -> Unit,
) {
    val title = stringResource(
        if (state.relativePath == null) R.string.snippets_new_snippet else R.string.snippets_edit_snippet,
    )
    val bodyError = state.error
    // The form is taller than half a screen; opening expanded keeps 取消 / 保存 in view.
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    ModalBottomSheet(onDismissRequest = onDismiss, sheetState = sheetState) {
        // ModalBottomSheet already pads for the IME; the content only needs to scroll under it.
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(FoldclipSpacing.lg),
            verticalArrangement = Arrangement.spacedBy(FoldclipSpacing.md),
        ) {
            Text(text = title, style = MaterialTheme.typography.titleLarge)
            OutlinedTextField(
                value = state.title,
                onValueChange = onTitleChange,
                modifier = Modifier.fillMaxWidth(),
                label = { Text(stringResource(R.string.snippet_title_label)) },
                supportingText = { Text(stringResource(R.string.snippet_title_placeholder_hint)) },
                singleLine = true,
            )
            OutlinedTextField(
                value = state.body,
                onValueChange = onBodyChange,
                modifier = Modifier.fillMaxWidth(),
                label = { Text(stringResource(R.string.snippet_body_label)) },
                supportingText = if (bodyError != null) {
                    { Text(bodyError) }
                } else {
                    null
                },
                isError = bodyError != null,
                minLines = 4,
                maxLines = 8,
            )
            Text(
                text = stringResource(R.string.snippet_group_value, groupName),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            // A bare row instead of SwitchRow: the sheet's fields sit on the 16dp sheet padding,
            // and a ListItem would add a second 16dp indent to this label.
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(vertical = FoldclipSpacing.sm),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = stringResource(R.string.snippet_enabled),
                    modifier = Modifier.weight(1f),
                )
                Switch(checked = state.enabled, onCheckedChange = onEnabledChange)
            }
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.End,
            ) {
                TextButton(onClick = onDismiss) { Text(stringResource(R.string.action_cancel)) }
                Spacer(modifier = Modifier.width(FoldclipSpacing.sm))
                Button(onClick = onSave) { Text(stringResource(R.string.action_save)) }
            }
        }
    }
}

// ---- Previews -------------------------------------------------------------------------------

@Preview(name = "Snippet editor · New", showBackground = true)
@Composable
private fun SnippetEditorNewPreview() {
    FoldclipTheme(dynamicColor = false) {
        SnippetEditorSheet(
            state = SnippetEditorState(groupId = "work"),
            groupName = "工作",
            onTitleChange = {},
            onBodyChange = {},
            onEnabledChange = {},
            onSave = {},
            onDismiss = {},
        )
    }
}

@Preview(name = "Snippet editor · Edit", showBackground = true)
@Composable
private fun SnippetEditorEditPreview() {
    FoldclipTheme(dynamicColor = false) {
        SnippetEditorSheet(
            state = SnippetEditorState(
                groupId = "work",
                title = "会议纪要",
                body = "今天确认了三件事：\n1. 发布节奏不变\n2. 下周对齐设计稿\n3. 补充回归测试",
                enabled = true,
                relativePath = "snippets/meeting-notes.md",
            ),
            groupName = "工作",
            onTitleChange = {},
            onBodyChange = {},
            onEnabledChange = {},
            onSave = {},
            onDismiss = {},
        )
    }
}

@Preview(name = "Snippet editor · Edit (dark)", showBackground = true, uiMode = Configuration.UI_MODE_NIGHT_YES)
@Composable
private fun SnippetEditorEditDarkPreview() {
    FoldclipTheme(dynamicColor = false) {
        SnippetEditorSheet(
            state = SnippetEditorState(
                groupId = "work",
                title = "",
                body = "",
                enabled = false,
                relativePath = "snippets/meeting-notes.md",
                error = "片段内容不能为空",
            ),
            groupName = "工作",
            onTitleChange = {},
            onBodyChange = {},
            onEnabledChange = {},
            onSave = {},
            onDismiss = {},
        )
    }
}
