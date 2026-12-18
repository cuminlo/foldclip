package com.foldclip.app.share

import android.app.Application
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewModelScope
import com.foldclip.app.R
import com.foldclip.app.core.CoreFailureFormatter
import com.foldclip.app.core.CoreResult
import com.foldclip.app.core.FoldclipRepository
import com.foldclip.app.core.ShareUnsupportedReason
import com.foldclip.app.core.SharedPayload
import com.foldclip.app.platform.CaptureSessionResult
import com.foldclip.app.platform.withCaptureSession
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import uniffi.foldclip_ffi.SnippetGroup

enum class ShareMode {
    TEXT,
    IMAGES,
    UNSUPPORTED,
}

data class ShareUiState(
    val mode: ShareMode,
    val textPreview: String = "",
    val imageCount: Int = 0,
    val unsupportedMessage: String? = null,
    val snippetPanelOpen: Boolean = false,
    val groups: List<SnippetGroup> = emptyList(),
    val groupsLoading: Boolean = false,
    val groupsLoaded: Boolean = false,
    val selectedGroupId: String = "",
    val creatingGroup: Boolean = false,
    val newGroupName: String = "",
    val snippetTitle: String = "",
    val busy: Boolean = false,
    val message: String? = null,
    val finished: Boolean = false,
)

class ShareReceiverViewModel(
    application: Application,
    private val payload: SharedPayload,
) : AndroidViewModel(application) {
    private val app: Application = application
    private val _uiState = MutableStateFlow(initialState(application, payload))
    val uiState: StateFlow<ShareUiState> = _uiState.asStateFlow()

    fun storeHistory() {
        if (_uiState.value.busy || _uiState.value.finished) return
        when (val data = payload) {
            is SharedPayload.Text -> launchStore { repository ->
                ShareStore.storeTextInHistory(repository, data.text)
            }

            is SharedPayload.Images -> launchStore { repository ->
                ShareStore.storeImagesInHistory(app, repository, data.images)
            }

            is SharedPayload.Unsupported -> Unit
        }
    }

    fun toggleSnippetPanel() {
        val current = _uiState.value
        if (current.busy || current.finished || current.mode != ShareMode.TEXT) return
        if (current.snippetPanelOpen) {
            _uiState.update { it.copy(snippetPanelOpen = false, message = null) }
            return
        }
        _uiState.update { it.copy(snippetPanelOpen = true, message = null) }
        if (!current.groupsLoaded) loadGroups()
    }

    fun retryLoadGroups() {
        val current = _uiState.value
        if (current.groupsLoading || current.busy || current.finished) return
        loadGroups()
    }

    fun selectSnippetGroup(groupId: String) {
        val current = _uiState.value
        if (current.busy || current.finished) return
        _uiState.update {
            it.copy(
                selectedGroupId = groupId,
                creatingGroup = false,
                message = null,
            )
        }
    }

    fun useNewSnippetGroup() {
        val current = _uiState.value
        if (current.busy || current.finished) return
        _uiState.update { it.copy(creatingGroup = true, message = null) }
    }

    fun useExistingSnippetGroup() {
        val current = _uiState.value
        if (current.busy || current.finished) return
        val selected = current.groups.firstOrNull { it.id == current.selectedGroupId }?.id
            ?: current.groups.firstOrNull { it.id != UNCATEGORIZED_GROUP_ID }?.id
            ?: current.groups.firstOrNull()?.id
            ?: ""
        _uiState.update {
            it.copy(
                creatingGroup = false,
                selectedGroupId = selected,
                message = null,
            )
        }
    }

    fun onNewGroupNameChange(value: String) {
        if (_uiState.value.busy || _uiState.value.finished) return
        _uiState.update { it.copy(newGroupName = value, message = null) }
    }

    fun onSnippetTitleChange(value: String) {
        if (_uiState.value.busy || _uiState.value.finished) return
        _uiState.update { it.copy(snippetTitle = value, message = null) }
    }

    fun saveSnippet() {
        val current = _uiState.value
        if (current.busy || current.finished || current.mode != ShareMode.TEXT || !current.snippetPanelOpen) return
        if (!current.groupsLoaded) return
        val textPayload = payload as? SharedPayload.Text ?: return
        val creatingGroup = current.creatingGroup || current.groups.isEmpty()
        if (creatingGroup) {
            if (current.newGroupName.isBlank()) {
                _uiState.update { it.copy(message = app.getString(R.string.share_error_group_name_required)) }
                return
            }
        } else if (current.selectedGroupId.isBlank()) {
            _uiState.update { it.copy(message = app.getString(R.string.share_error_group_required)) }
            return
        }
        val newGroupName = if (creatingGroup) current.newGroupName.trim() else null
        val selectedGroupId = if (creatingGroup) null else current.selectedGroupId
        launchStore { repository ->
            ShareStore.storeSnippet(
                repository = repository,
                body = textPayload.text,
                title = current.snippetTitle,
                selectedGroupId = selectedGroupId,
                newGroupName = newGroupName,
            )
        }
    }

    private fun loadGroups() {
        _uiState.update { it.copy(groupsLoading = true, message = null) }
        viewModelScope.launch {
            val errorMessage: String?
            val groups: List<SnippetGroup>?
            when (val session = withCaptureSession(app) { repository -> repository.listSnippetGroups() }) {
                is CaptureSessionResult.Completed -> when (val result = session.value) {
                    is CoreResult.Ok -> {
                        groups = result.value
                        errorMessage = null
                    }

                    is CoreResult.Failed -> {
                        groups = null
                        errorMessage = result.message
                    }

                    CoreResult.Unavailable -> {
                        groups = null
                        errorMessage = app.getString(R.string.capture_not_initialized)
                    }
                }

                CaptureSessionResult.PermissionMissing -> {
                    groups = null
                    errorMessage = app.getString(R.string.capture_permission_missing)
                }

                CaptureSessionResult.NotInitialized -> {
                    groups = null
                    errorMessage = app.getString(R.string.capture_not_initialized)
                }

                is CaptureSessionResult.EngineFailed -> {
                    groups = null
                    errorMessage = app.getString(R.string.capture_engine_failed, session.message)
                }
            }

            if (groups == null) {
                _uiState.update {
                    it.copy(
                        groupsLoading = false,
                        message = errorMessage ?: app.getString(R.string.capture_engine_failed_generic),
                    )
                }
                return@launch
            }
            _uiState.update { current ->
                val selected = current.selectedGroupId.takeIf { id -> groups.any { it.id == id } }
                    ?: groups.firstOrNull { it.id != UNCATEGORIZED_GROUP_ID }?.id
                    ?: groups.firstOrNull()?.id
                    ?: ""
                current.copy(
                    groups = groups,
                    groupsLoading = false,
                    groupsLoaded = true,
                    selectedGroupId = selected,
                    creatingGroup = groups.isEmpty() || current.creatingGroup,
                )
            }
        }
    }

    private fun launchStore(block: suspend (FoldclipRepository) -> ShareStoreOutcome) {
        if (_uiState.value.busy || _uiState.value.finished) return
        _uiState.update { it.copy(busy = true, message = null) }
        viewModelScope.launch {
            val outcome = try {
                when (val session = withCaptureSession(app) { repository -> block(repository) }) {
                    is CaptureSessionResult.Completed -> session.value
                    CaptureSessionResult.PermissionMissing -> ShareStoreOutcome.Failed(
                        app.getString(R.string.capture_permission_missing),
                    )

                    CaptureSessionResult.NotInitialized -> ShareStoreOutcome.Failed(
                        app.getString(R.string.capture_not_initialized),
                    )

                    is CaptureSessionResult.EngineFailed -> ShareStoreOutcome.Failed(
                        app.getString(R.string.capture_engine_failed, session.message),
                    )
                }
            } catch (e: CancellationException) {
                throw e
            } catch (t: Throwable) {
                ShareStoreOutcome.Failed(CoreFailureFormatter.describe(t))
            }
            _uiState.update { current ->
                when (outcome) {
                    is ShareStoreOutcome.Failed -> current.copy(busy = false, message = outcome.message)
                    is ShareStoreOutcome.HistorySaved,
                    is ShareStoreOutcome.SnippetSaved -> current.copy(busy = false, finished = true, message = null)
                }
            }
        }
    }

    companion object {
        const val UNCATEGORIZED_GROUP_ID = "__uncategorized__"

        fun factory(application: Application, payload: SharedPayload): ViewModelProvider.Factory =
            object : ViewModelProvider.Factory {
                @Suppress("UNCHECKED_CAST")
                override fun <T : ViewModel> create(modelClass: Class<T>): T {
                    if (!modelClass.isAssignableFrom(ShareReceiverViewModel::class.java)) {
                        throw IllegalArgumentException("Unknown ViewModel class: ${modelClass.name}")
                    }
                    return ShareReceiverViewModel(application, payload) as T
                }
            }

        private fun initialState(application: Application, payload: SharedPayload): ShareUiState =
            when (payload) {
                is SharedPayload.Text -> ShareUiState(
                    mode = ShareMode.TEXT,
                    textPreview = previewOf(payload.text),
                )

                is SharedPayload.Images -> ShareUiState(
                    mode = ShareMode.IMAGES,
                    imageCount = payload.images.size,
                )

                is SharedPayload.Unsupported -> ShareUiState(
                    mode = ShareMode.UNSUPPORTED,
                    unsupportedMessage = application.getString(unsupportedStringRes(payload.reason)),
                )
            }

        private fun unsupportedStringRes(reason: ShareUnsupportedReason): Int = when (reason) {
            ShareUnsupportedReason.NO_TEXT -> R.string.share_unsupported_no_text
            ShareUnsupportedReason.NO_IMAGE -> R.string.share_unsupported_no_image
            ShareUnsupportedReason.INVALID_URI -> R.string.share_unsupported_invalid_uri
            ShareUnsupportedReason.UNSUPPORTED_TYPE -> R.string.share_unsupported_type
            ShareUnsupportedReason.UNSUPPORTED_ACTION -> R.string.share_unsupported_action
        }

        private fun previewOf(text: String): String {
            val normalized = text.trim().replace(WHITESPACE, " ")
            return if (normalized.length <= PREVIEW_MAX_CHARS) {
                normalized
            } else {
                normalized.take(PREVIEW_MAX_CHARS) + "…"
            }
        }

        private const val PREVIEW_MAX_CHARS = 180
        private val WHITESPACE = Regex("\\s+")
    }
}
