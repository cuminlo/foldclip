package com.foldclip.app.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.foldclip.app.FoldclipViewModel
import com.foldclip.app.OpenStatus
import com.foldclip.app.platform.AllFilesAccess

@Composable
fun FoldclipApp(viewModel: FoldclipViewModel) {
    val state by viewModel.uiState.collectAsStateWithLifecycle()
    val context = LocalContext.current
    val lifecycleOwner = LocalLifecycleOwner.current

    // Re-check MANAGE_EXTERNAL_STORAGE when returning from the system settings screen.
    DisposableEffect(lifecycleOwner, viewModel) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_RESUME) {
                viewModel.refreshPermission()
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose { lifecycleOwner.lifecycle.removeObserver(observer) }
    }

    Surface(
        modifier = Modifier.fillMaxSize(),
        color = MaterialTheme.colorScheme.background,
    ) {
        when {
            !state.hasPermission -> PermissionScreen(
                state = state,
                onRequestPermission = {
                    val launched = try {
                        AllFilesAccess.openSettings(context)
                    } catch (_: Throwable) {
                        false
                    }
                    viewModel.onPermissionRequestHandled(launched)
                },
                onRefreshPermission = viewModel::refreshPermission,
            )

            state.isEditingSyncFolder || state.openStatus !is OpenStatus.Open -> SetupScreen(
                state = state,
                onInputChange = viewModel::onSyncFolderInputChanged,
                onUseDefault = viewModel::useDefaultSyncFolder,
                onConfirm = viewModel::confirmSyncFolder,
                onCancel = if (state.openStatus is OpenStatus.Open) {
                    ({ viewModel.cancelEditingSyncFolder() })
                } else {
                    null
                },
            )

            else -> HomeScreen(
                state = state,
                open = state.openStatus as OpenStatus.Open,
                onEditSyncFolder = viewModel::startEditingSyncFolder,
            )
        }
    }
}
