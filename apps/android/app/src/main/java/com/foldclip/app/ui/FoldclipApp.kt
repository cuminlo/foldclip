package com.foldclip.app.ui

import android.content.Intent
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Icon
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.foldclip.app.AppTab
import com.foldclip.app.ConfirmDialog
import com.foldclip.app.FoldclipUiState
import com.foldclip.app.FoldclipViewModel
import com.foldclip.app.OpenStatus
import com.foldclip.app.R
import com.foldclip.app.UiEffect
import com.foldclip.app.platform.AllFilesAccess
import com.foldclip.app.platform.ShareUri
import com.foldclip.app.platform.Sharing
import com.foldclip.app.ui.history.ClipActions
import com.foldclip.app.ui.history.ClipPreviewDialog
import com.foldclip.app.ui.history.HistoryTab
import com.foldclip.app.ui.history.SaveAsSnippetDialog
import com.foldclip.app.ui.icons.FoldclipIcons
import com.foldclip.app.ui.snippets.SnippetActions
import com.foldclip.app.ui.snippets.SnippetEditorSheet
import com.foldclip.app.ui.snippets.SnippetGroupDialog
import com.foldclip.app.ui.snippets.SnippetsTab
import com.foldclip.app.ui.settings.SettingsTab
import kotlinx.coroutines.flow.collect
import uniffi.foldclip_ffi.ClipKind

@Composable
fun FoldclipApp(viewModel: FoldclipViewModel) {
    val state by viewModel.uiState.collectAsStateWithLifecycle()
    val context = LocalContext.current
    val lifecycleOwner = LocalLifecycleOwner.current
    val snackbarHostState = remember { SnackbarHostState() }
    val undoLabel = stringResource(R.string.action_undo)

    // ON_RESUME re-checks MANAGE_EXTERNAL_STORAGE and reconciles the Sync Folder;
    // ON_START/ON_STOP drive the idle-image-cache trimming window.
    DisposableEffect(lifecycleOwner, viewModel) {
        val observer = LifecycleEventObserver { _, event ->
            when (event) {
                Lifecycle.Event.ON_RESUME -> viewModel.onResume()
                Lifecycle.Event.ON_START -> viewModel.onForeground()
                Lifecycle.Event.ON_STOP -> viewModel.onBackground()
                else -> Unit
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose { lifecycleOwner.lifecycle.removeObserver(observer) }
    }

    LaunchedEffect(viewModel) {
        viewModel.effects.collect { effect ->
            val intent = when (effect) {
                is UiEffect.ShareText -> Sharing.shareText(effect.text)
                is UiEffect.ShareImage -> Sharing.shareImage(ShareUri(effect.uri, effect.mime))
            }
            runCatching { context.startActivity(Intent.createChooser(intent, null)) }
        }
    }

    LaunchedEffect(state.notice, state.undoCapturePath) {
        val notice = state.notice ?: return@LaunchedEffect
        val undoPath = state.undoCapturePath
        val result = snackbarHostState.showSnackbar(
            message = notice,
            actionLabel = if (undoPath != null) undoLabel else null,
            duration = if (undoPath != null) SnackbarDuration.Long else SnackbarDuration.Short,
        )
        viewModel.consumeNotice()
        if (result == SnackbarResult.ActionPerformed && undoPath != null) {
            viewModel.undoCapturedClip(undoPath)
        }
    }

    val open = state.openStatus as? OpenStatus.Open
    when {
        // First run, a failed open, or an open the user started from the setup screen.
        !state.hasPermission || open == null && (state.openStatus !is OpenStatus.Opening || state.openingFromSetup) ->
            Surface(modifier = Modifier.fillMaxSize()) {
                SetupScreen(
                    state = state,
                    onRequestPermission = {
                        val launched = AllFilesAccess.openSettings(context)
                        viewModel.onPermissionRequestHandled(launched)
                    },
                    onOpenFolder = viewModel::confirmSyncFolder,
                    onEditFolder = viewModel::openSyncFolderSheet,
                )
            }

        // Cold start on a saved Sync Folder: no setup screen flash while the session opens.
        open == null -> Surface(modifier = Modifier.fillMaxSize()) {}

        else -> MainScaffold(
            state = state,
            open = open,
            viewModel = viewModel,
            snackbarHostState = snackbarHostState,
        )
    }

    if (state.syncFolderSheetVisible) {
        SyncFolderSheet(
            input = state.syncFolderInput,
            error = state.inputError,
            defaultPath = state.defaultSyncFolder,
            onValueChange = viewModel::onSyncFolderInputChanged,
            onUseDefault = viewModel::useDefaultSyncFolder,
            onConfirm = viewModel::confirmSyncFolder,
            onDismiss = viewModel::dismissSyncFolderSheet,
        )
    }
}

@Composable
private fun MainScaffold(
    state: FoldclipUiState,
    open: OpenStatus.Open,
    viewModel: FoldclipViewModel,
    snackbarHostState: SnackbarHostState,
) {
    BackHandler(enabled = state.snippetEditor != null || state.groupEditor != null || state.saveAsSnippet != null || state.previewClip != null) {
        viewModel.dismissSnippetEditor()
        viewModel.dismissGroupEditor()
        viewModel.dismissSaveAsSnippet()
        viewModel.dismissPreview()
    }

    val clipActions = ClipActions(
        onCopyText = viewModel::copyClipText,
        onCopyImage = viewModel::copyClipImage,
        onTogglePin = viewModel::togglePin,
        onOpenPreview = viewModel::openPreview,
        onSaveAsSnippet = viewModel::saveAsSnippet,
        onShare = viewModel::shareClip,
        onDelete = viewModel::requestDeleteClip,
    )
    val snippetActions = SnippetActions(
        onCopy = viewModel::copySnippetText,
        onEdit = viewModel::openSnippetEditorBySummary,
        onToggleEnabled = { summary, enabled -> viewModel.setSnippetEnabled(summary.relativePath, enabled) },
        onMove = { summary, up -> viewModel.moveSnippet(summary.relativePath, up) },
        onDelete = viewModel::requestDeleteSnippet,
        onAddSnippet = viewModel::openNewSnippet,
        onRenameGroup = viewModel::openGroupEditor,
        onToggleGroup = { group, enabled -> viewModel.setSnippetGroupEnabled(group.id, enabled) },
        onMoveGroup = { group, up -> viewModel.moveGroup(group.id, up) },
        onDeleteGroup = viewModel::requestDeleteGroup,
        onAddGroup = viewModel::openNewGroup,
    )

    Scaffold(
        modifier = Modifier.fillMaxSize(),
        // Each tab owns a TopAppBar that consumes the status-bar inset and the bottom bar owns
        // the navigation inset; the Scaffold keeps only the horizontal safe-drawing padding so
        // trailing controls never sit under a landscape navigation bar or cutout.
        contentWindowInsets = WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal),
        snackbarHost = { SnackbarHost(hostState = snackbarHostState) },
        bottomBar = {
            NavigationBar {
                AppTab.entries.forEach { tab ->
                    NavigationBarItem(
                        selected = state.tab == tab,
                        onClick = { viewModel.selectTab(tab) },
                        icon = {
                            Icon(
                                imageVector = when (tab) {
                                    AppTab.History -> FoldclipIcons.ContentPaste
                                    AppTab.Snippets -> FoldclipIcons.Bookmark
                                    AppTab.Settings -> Icons.Filled.Settings
                                },
                                contentDescription = null,
                            )
                        },
                        label = { Text(stringResource(tab.label)) },
                    )
                }
            }
        },
    ) { padding ->
        Box(
            modifier = Modifier
                .fillMaxSize()
                .padding(padding),
        ) {
            when (state.tab) {
                AppTab.History -> HistoryTab(
                    state = state.history,
                    thumbnails = viewModel.thumbnails,
                    onQueryChange = viewModel::onHistoryQueryChanged,
                    onToggleGroup = viewModel::toggleFoldGroup,
                    onCopySnippet = { summary -> viewModel.copySnippetText(summary) },
                    actions = clipActions,
                    onRetry = viewModel::retryHistoryLoad,
                )

                AppTab.Snippets -> SnippetsTab(
                    state = state.snippets,
                    onQueryChange = viewModel::onSnippetQueryChanged,
                    onToggleGroup = viewModel::toggleSnippetGroupCollapsed,
                    actions = snippetActions,
                    onRetry = viewModel::retrySnippetsLoad,
                )

                AppTab.Settings -> SettingsTab(
                    state = state.settings,
                    open = open,
                    onDraftChange = viewModel::onDraftChanged,
                    onToggleMoveToTop = viewModel::toggleMoveToTopOnPaste,
                    onSaveConfig = viewModel::saveConfig,
                    onReconcile = viewModel::reconcileNow,
                    onRebuildCache = viewModel::requestRebuildCache,
                    onChangeSyncFolder = viewModel::openSyncFolderSheet,
                    onShizukuEnabledChange = viewModel::setShizukuEnabled,
                    onShizukuAuthorize = viewModel::authorizeShizuku,
                    onShizukuReconnect = viewModel::reconnectShizuku,
                    onShizukuBlacklistChange = viewModel::onShizukuBlacklistInputChanged,
                    onSaveShizukuBlacklist = viewModel::saveShizukuBlacklist,
                    onToggleNotification = viewModel::setNotificationEnabled,
                    recentEvents = state.recentEvents,
                )
            }
        }
    }

    // Switching folders keeps the previous session on screen under a blocking scrim.
    if (state.switchingFolder) {
        ModalProgressScrim(text = stringResource(R.string.setup_folder_switching))
    }
    state.previewClip?.let { clip ->
        ClipPreviewDialog(
            clip = clip,
            repository = viewModel.repository,
            onCopy = { if (clip.kind == ClipKind.IMAGE) viewModel.copyClipImage(clip) else viewModel.copyClipText(clip) },
            onDismiss = viewModel::dismissPreview,
        )
    }
    state.saveAsSnippet?.let { draft ->
        SaveAsSnippetDialog(
            state = draft,
            groups = state.snippets.groups,
            onGroupChange = viewModel::onSaveAsSnippetGroupChanged,
            onTitleChange = viewModel::onSaveAsSnippetTitleChanged,
            onConfirm = viewModel::confirmSaveAsSnippet,
            onDismiss = viewModel::dismissSaveAsSnippet,
        )
    }
    state.snippetEditor?.let { editor ->
        SnippetEditorSheet(
            state = editor,
            groupName = state.snippets.groups.firstOrNull { it.id == editor.groupId }?.name ?: "",
            onTitleChange = viewModel::onSnippetEditorTitleChanged,
            onBodyChange = viewModel::onSnippetEditorBodyChanged,
            onEnabledChange = viewModel::onSnippetEditorEnabledChanged,
            onSave = viewModel::saveSnippetEditor,
            onDismiss = viewModel::dismissSnippetEditor,
        )
    }
    state.groupEditor?.let { editor ->
        SnippetGroupDialog(
            state = editor,
            onNameChange = viewModel::onGroupNameChanged,
            onEnabledChange = viewModel::onGroupEnabledChanged,
            onSave = viewModel::saveGroupEditor,
            onDismiss = viewModel::dismissGroupEditor,
        )
    }
    state.dialog?.let { dialog ->
        ConfirmationDialog(dialog = dialog, onConfirm = viewModel::confirmDialog, onDismiss = viewModel::dismissDialog)
    }
}

@Composable
private fun ConfirmationDialog(dialog: ConfirmDialog, onConfirm: () -> Unit, onDismiss: () -> Unit) {
    val title: String
    val body: String
    when (dialog) {
        is ConfirmDialog.DeleteClip -> {
            title = stringResource(R.string.confirm_delete_clip_title)
            body = stringResource(R.string.confirm_delete_clip_body)
        }

        is ConfirmDialog.DeleteSnippet -> {
            title = stringResource(R.string.confirm_delete_snippet_title)
            body = stringResource(R.string.confirm_delete_snippet_body, dialog.title)
        }

        is ConfirmDialog.DeleteGroup -> {
            title = stringResource(R.string.confirm_delete_group_title)
            body = stringResource(R.string.confirm_delete_group_body, dialog.name)
        }

        ConfirmDialog.RebuildLocalCache -> {
            title = stringResource(R.string.confirm_rebuild_cache_title)
            body = stringResource(R.string.confirm_rebuild_cache_body)
        }
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(title) },
        text = { Text(body) },
        confirmButton = {
            TextButton(onClick = onConfirm) {
                Text(
                    text = stringResource(R.string.action_confirm),
                    color = if (dialog is ConfirmDialog.RebuildLocalCache) {
                        MaterialTheme.colorScheme.primary
                    } else {
                        MaterialTheme.colorScheme.error
                    },
                )
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text(stringResource(R.string.action_cancel)) }
        },
    )
}
