package com.foldclip.app.ui

import android.content.res.Configuration
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.Alignment
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import com.foldclip.app.FoldclipUiState
import com.foldclip.app.OpenStatus
import com.foldclip.app.R
import com.foldclip.app.ui.icons.FoldclipIcons

/**
 * First-run setup: one screen, two stages (storage permission, then the Sync Folder).
 * Never re-entered from Settings; changing the folder later goes through [SyncFolderSheet].
 */
@Composable
fun SetupScreen(
    state: FoldclipUiState,
    onRequestPermission: () -> Unit,
    onOpenFolder: () -> Unit,
    onEditFolder: () -> Unit,
) {
    var showInfo by remember { mutableStateOf(false) }
    val failure = state.openStatus as? OpenStatus.Failed
    val opening = state.openStatus is OpenStatus.Opening

    // 8dp screen padding + ListItem's built-in 16dp keeps icon rows flush with the headings.
    Column(
        modifier = Modifier
            .fillMaxSize()
            .windowInsetsPadding(WindowInsets.safeDrawing)
            .imePadding()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = FoldclipSpacing.sm),
        verticalArrangement = Arrangement.spacedBy(FoldclipSpacing.md),
    ) {
        Spacer(modifier = Modifier.height(FoldclipSpacing.sm))
        Row(
            modifier = Modifier.padding(horizontal = FoldclipSpacing.md),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            BrandHeader(
                subtitle = stringResource(R.string.setup_app_tagline),
                modifier = Modifier.weight(1f),
            )
            InfoButton(onClick = { showInfo = true })
        }
        if (state.hasPermission) {
            FolderStage(
                path = state.syncFolderInput,
                failure = failure,
                opening = opening,
                onOpen = onOpenFolder,
                onEdit = onEditFolder,
            )
        } else {
            PermissionStage(
                requested = state.permissionRequested,
                launchFailed = state.settingsLaunchFailed,
                onRequest = onRequestPermission,
            )
        }
    }

    if (showInfo) {
        val titleRes = if (state.hasPermission) R.string.setup_info_folder_title else R.string.setup_info_permission_title
        val bodyRes = if (state.hasPermission) R.string.setup_info_folder_body else R.string.setup_info_permission_body
        ExplainerSheet(
            title = stringResource(titleRes),
            body = stringResource(bodyRes),
            onDismiss = { showInfo = false },
        )
    }
}

@Composable
private fun PermissionStage(requested: Boolean, launchFailed: Boolean, onRequest: () -> Unit) {
    StageTitle(stringResource(R.string.setup_permission_title))
    Text(
        text = stringResource(R.string.setup_permission_body),
        style = MaterialTheme.typography.bodyLarge,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.padding(horizontal = FoldclipSpacing.md),
    )
    IconRow(icon = FoldclipIcons.Folder, headline = stringResource(R.string.setup_feature_folder))
    IconRow(icon = Icons.Filled.Lock, headline = stringResource(R.string.setup_feature_private))
    IconRow(icon = FoldclipIcons.Shield, headline = stringResource(R.string.setup_feature_revocable))
    Spacer(modifier = Modifier.height(FoldclipSpacing.sm))
    CtaButton(onClick = onRequest) {
        Text(stringResource(if (requested) R.string.setup_permission_action_again else R.string.setup_permission_action))
    }
    if (requested) {
        Text(
            text = stringResource(if (launchFailed) R.string.setup_permission_launch_failed else R.string.setup_permission_pending),
            style = MaterialTheme.typography.bodyMedium,
            color = if (launchFailed) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(horizontal = FoldclipSpacing.md),
        )
    }
    Text(
        text = stringResource(R.string.setup_permission_footer),
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.padding(horizontal = FoldclipSpacing.md),
    )
}

@Composable
private fun FolderStage(
    path: String,
    failure: OpenStatus.Failed?,
    opening: Boolean,
    onOpen: () -> Unit,
    onEdit: () -> Unit,
) {
    StageTitle(stringResource(R.string.setup_folder_title))
    ValueRow(
        headline = stringResource(R.string.setup_folder_row),
        value = failure?.let { stringResource(R.string.setup_folder_open_failed, it.message) } ?: path,
        isError = failure != null,
        monospace = failure == null,
        trailing = {
            TextButton(onClick = onEdit, enabled = !opening) {
                Text(stringResource(R.string.action_change))
            }
        },
    )
    CtaButton(onClick = onOpen, enabled = !opening) {
        if (opening) {
            CircularProgressIndicator(
                modifier = Modifier.size(FoldclipSizes.inlineProgress),
                strokeWidth = 2.dp,
                color = LocalContentColor.current,
            )
            Spacer(modifier = Modifier.width(FoldclipSpacing.sm))
        }
        Text(
            text = stringResource(
                when {
                    opening -> R.string.setup_folder_opening
                    failure != null -> R.string.setup_folder_retry_action
                    else -> R.string.setup_folder_open_action
                },
            ),
        )
    }
}

@Composable
private fun StageTitle(text: String) {
    Text(
        text = text,
        style = MaterialTheme.typography.headlineSmall,
        modifier = Modifier.padding(horizontal = FoldclipSpacing.md),
    )
}

@Composable
private fun CtaButton(onClick: () -> Unit, enabled: Boolean = true, content: @Composable () -> Unit) {
    Button(
        onClick = onClick,
        enabled = enabled,
        shape = MaterialTheme.shapes.large,
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = FoldclipSpacing.md)
            .height(FoldclipSizes.ctaHeight),
    ) {
        content()
    }
}

// ---- Previews -------------------------------------------------------------------------------

@Preview(name = "Setup · Permission", showBackground = true)
@Composable
private fun PermissionStagePreview() {
    FoldclipTheme(dynamicColor = false) {
        SetupScreen(previewState(), onRequestPermission = {}, onOpenFolder = {}, onEditFolder = {})
    }
}

@Preview(name = "Setup · Permission requested", showBackground = true)
@Composable
private fun PermissionRequestedPreview() {
    FoldclipTheme(dynamicColor = false) {
        SetupScreen(
            previewState().copy(permissionRequested = true, settingsLaunchFailed = true),
            onRequestPermission = {},
            onOpenFolder = {},
            onEditFolder = {},
        )
    }
}

@Preview(name = "Setup · Folder", showBackground = true)
@Composable
private fun FolderStagePreview() {
    FoldclipTheme(dynamicColor = false) {
        SetupScreen(previewState().copy(hasPermission = true), onRequestPermission = {}, onOpenFolder = {}, onEditFolder = {})
    }
}

@Preview(name = "Setup · Folder failed (dark)", showBackground = true, uiMode = Configuration.UI_MODE_NIGHT_YES)
@Composable
private fun FolderFailedPreview() {
    FoldclipTheme(dynamicColor = false) {
        SetupScreen(
            previewState().copy(hasPermission = true, openStatus = OpenStatus.Failed("Sync Folder 不可写")),
            onRequestPermission = {},
            onOpenFolder = {},
            onEditFolder = {},
        )
    }
}

private fun previewState() = FoldclipUiState(
    defaultSyncFolder = "/storage/emulated/0/Documents/foldclip",
    localCacheDir = "/data/user/0/com.foldclip.app/cache/foldclip",
    syncFolderInput = "/storage/emulated/0/Documents/foldclip",
)
