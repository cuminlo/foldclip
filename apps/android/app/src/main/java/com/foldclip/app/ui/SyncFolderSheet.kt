package com.foldclip.app.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import com.foldclip.app.R

/**
 * The only way to edit the Sync Folder path, shared by first-run setup and Settings › 更改.
 * The field's supporting line carries the default path or the validation error, never both.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SyncFolderSheet(
    input: String,
    error: String?,
    defaultPath: String,
    onValueChange: (String) -> Unit,
    onUseDefault: () -> Unit,
    onConfirm: () -> Unit,
    onDismiss: () -> Unit,
) {
    ModalBottomSheet(onDismissRequest = onDismiss) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = FoldclipSpacing.lg, end = FoldclipSpacing.lg, bottom = FoldclipSpacing.lg),
            verticalArrangement = Arrangement.spacedBy(FoldclipSpacing.md),
        ) {
            Text(text = stringResource(R.string.setup_folder_sheet_title), style = MaterialTheme.typography.titleLarge)
            OutlinedTextField(
                value = input,
                onValueChange = onValueChange,
                modifier = Modifier.fillMaxWidth(),
                singleLine = true,
                label = { Text(stringResource(R.string.setup_folder_path_label)) },
                supportingText = {
                    Text(
                        text = error ?: stringResource(R.string.setup_folder_default, defaultPath),
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                },
                isError = error != null,
                shape = MaterialTheme.shapes.small,
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                keyboardActions = KeyboardActions(onDone = { onConfirm() }),
            )
            Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                TextButton(onClick = onUseDefault) {
                    Text(stringResource(R.string.setup_folder_use_default))
                }
                Spacer(modifier = Modifier.width(FoldclipSpacing.sm))
                Button(onClick = onConfirm) {
                    Text(stringResource(R.string.action_confirm))
                }
            }
        }
    }
}
