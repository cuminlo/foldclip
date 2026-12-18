package com.foldclip.app.share

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.foldclip.app.platform.ShareIntentParser
import com.foldclip.app.ui.FoldclipTheme

/**
 * Transparent host for the system share sheet. Displays only the lightweight share bottom sheet
 * and finishes as soon as content is committed, returning the user to the source app.
 */
class ShareReceiverActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        val payload = ShareIntentParser.parse(intent)
        val viewModel = ViewModelProvider(
            this,
            ShareReceiverViewModel.factory(application, payload),
        )[ShareReceiverViewModel::class.java]
        setContent {
            FoldclipTheme {
                val state by viewModel.uiState.collectAsStateWithLifecycle()
                LaunchedEffect(state.finished) {
                    if (state.finished) finish()
                }
                ShareReceiverSheet(
                    state = state,
                    onStoreHistory = viewModel::storeHistory,
                    onToggleSnippet = viewModel::toggleSnippetPanel,
                    onRetryGroups = viewModel::retryLoadGroups,
                    onSelectGroup = viewModel::selectSnippetGroup,
                    onUseNewGroup = viewModel::useNewSnippetGroup,
                    onUseExistingGroup = viewModel::useExistingSnippetGroup,
                    onNewGroupNameChange = viewModel::onNewGroupNameChange,
                    onSnippetTitleChange = viewModel::onSnippetTitleChange,
                    onSaveSnippet = viewModel::saveSnippet,
                    onDismiss = { if (!state.busy) finish() },
                )
            }
        }
    }
}
