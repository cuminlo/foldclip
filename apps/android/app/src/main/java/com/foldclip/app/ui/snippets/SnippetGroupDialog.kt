package com.foldclip.app.ui.snippets

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.tooling.preview.Preview
import com.foldclip.app.GroupEditorState
import com.foldclip.app.R
import com.foldclip.app.ui.FoldclipSpacing
import com.foldclip.app.ui.FoldclipTheme

@Composable
fun SnippetGroupDialog(
    state: GroupEditorState,
    onNameChange: (String) -> Unit,
    onEnabledChange: (Boolean) -> Unit,
    onSave: () -> Unit,
    onDismiss: () -> Unit,
) {
    val nameError = state.error
    AlertDialog(
        onDismissRequest = onDismiss,
        title = {
            Text(
                text = if (state.groupId == null) stringResource(R.string.snippets_new_group) else stringResource(R.string.snippets_edit_group),
            )
        },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(FoldclipSpacing.md)) {
                OutlinedTextField(
                    value = state.name,
                    onValueChange = onNameChange,
                    modifier = Modifier.fillMaxWidth(),
                    label = { Text(stringResource(R.string.snippet_group_name_label)) },
                    supportingText = if (nameError != null) {
                        { Text(nameError) }
                    } else {
                        null
                    },
                    isError = nameError != null,
                    singleLine = true,
                )
                if (state.groupId != null) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(
                            text = stringResource(R.string.snippet_group_enabled),
                            style = MaterialTheme.typography.bodyMedium,
                            modifier = Modifier.weight(1f),
                        )
                        Switch(checked = state.enabled, onCheckedChange = onEnabledChange)
                    }
                }
            }
        },
        confirmButton = {
            TextButton(onClick = onSave) { Text(stringResource(R.string.action_save)) }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text(stringResource(R.string.action_cancel)) }
        },
    )
}

// ---- Previews -------------------------------------------------------------------------------

@Preview(name = "Snippet group · Edit", showBackground = true)
@Composable
private fun SnippetGroupDialogPreview() {
    FoldclipTheme(dynamicColor = false) {
        SnippetGroupDialog(
            state = GroupEditorState(groupId = "work", name = "工作", enabled = true),
            onNameChange = {},
            onEnabledChange = {},
            onSave = {},
            onDismiss = {},
        )
    }
}
