package com.foldclip.app

import android.app.Application
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import com.foldclip.app.core.CoreEngineRunner
import com.foldclip.app.core.CoreEventDispatcher
import com.foldclip.app.core.CoreEventFormatter
import com.foldclip.app.core.CoreOpenResult
import com.foldclip.app.core.LocalPaths
import com.foldclip.app.data.FoldclipPreferences
import com.foldclip.app.platform.AllFilesAccess
import com.foldclip.app.platform.AndroidStoragePaths
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

sealed interface OpenStatus {
    data object Idle : OpenStatus
    data object Opening : OpenStatus
    data class Open(
        val syncFolderPath: String,
        val cacheDirPath: String,
        val coreVersion: String,
    ) : OpenStatus

    data class Failed(val message: String) : OpenStatus
}

data class FoldclipUiState(
    val hasPermission: Boolean = false,
    val permissionRequested: Boolean = false,
    val settingsLaunchFailed: Boolean = false,
    val defaultSyncFolder: String,
    val localCacheDir: String,
    val syncFolderInput: String,
    val inputError: String? = null,
    val isEditingSyncFolder: Boolean = true,
    val openStatus: OpenStatus = OpenStatus.Idle,
    val coreVersion: String? = null,
    val recentEvents: List<String> = emptyList(),
)

class FoldclipViewModel(application: Application) : AndroidViewModel(application) {
    private val preferences = FoldclipPreferences(application)
    private val eventDispatcher = CoreEventDispatcher()
    private val runner = CoreEngineRunner(eventDispatcher)
    private val defaultSyncFolder = AndroidStoragePaths.defaultSyncFolderPath()
    private val localCacheDir = AndroidStoragePaths.localCacheDir(application)

    private val _uiState = MutableStateFlow(
        FoldclipUiState(
            defaultSyncFolder = defaultSyncFolder,
            localCacheDir = localCacheDir,
            syncFolderInput = defaultSyncFolder,
        ),
    )
    val uiState: StateFlow<FoldclipUiState> = _uiState.asStateFlow()

    init {
        refreshPermission()
        observeEvents()
        loadSavedSyncFolder()
        loadCoreVersion()
    }

    fun refreshPermission() {
        val granted = try {
            AllFilesAccess.isGranted()
        } catch (_: Throwable) {
            false
        }
        _uiState.update { state ->
            if (granted) {
                state.copy(hasPermission = true, settingsLaunchFailed = false)
            } else {
                state.copy(hasPermission = false)
            }
        }
    }

    fun onPermissionRequestHandled(launched: Boolean) {
        _uiState.update { state ->
            state.copy(
                permissionRequested = true,
                settingsLaunchFailed = !launched,
            )
        }
    }

    fun onSyncFolderInputChanged(value: String) {
        _uiState.update { state ->
            state.copy(syncFolderInput = value, inputError = null)
        }
    }

    fun useDefaultSyncFolder() {
        _uiState.update { state ->
            state.copy(syncFolderInput = state.defaultSyncFolder, inputError = null)
        }
    }

    fun startEditingSyncFolder() {
        _uiState.update { state ->
            if (state.openStatus is OpenStatus.Opening) return@update state
            val currentPath = (state.openStatus as? OpenStatus.Open)?.syncFolderPath
                ?: state.syncFolderInput
            state.copy(
                isEditingSyncFolder = true,
                syncFolderInput = currentPath,
                inputError = null,
            )
        }
    }

    fun cancelEditingSyncFolder() {
        _uiState.update { state ->
            val open = state.openStatus as? OpenStatus.Open ?: return@update state
            state.copy(
                isEditingSyncFolder = false,
                syncFolderInput = open.syncFolderPath,
                inputError = null,
            )
        }
    }

    fun confirmSyncFolder() {
        val state = _uiState.value
        if (state.openStatus is OpenStatus.Opening) return

        val validation = LocalPaths.validateSyncFolder(state.syncFolderInput, state.localCacheDir)
        val normalizedPath = validation.path
        if (normalizedPath == null) {
            _uiState.update { it.copy(inputError = validation.error) }
            return
        }

        _uiState.update {
            it.copy(
                syncFolderInput = normalizedPath,
                inputError = null,
                isEditingSyncFolder = true,
                openStatus = OpenStatus.Opening,
            )
        }

        viewModelScope.launch {
            when (val result = runner.open(normalizedPath, localCacheDir)) {
                is CoreOpenResult.Opened -> {
                    try {
                        preferences.setSyncFolderPath(result.syncFolderPath)
                    } catch (_: Throwable) {
                        // Persistence is best effort; the session is already open and usable.
                    }
                    _uiState.update { current ->
                        current.copy(
                            isEditingSyncFolder = false,
                            openStatus = OpenStatus.Open(
                                syncFolderPath = result.syncFolderPath,
                                cacheDirPath = result.cacheDirPath,
                                coreVersion = result.coreVersion,
                            ),
                            coreVersion = result.coreVersion,
                        )
                    }
                }

                is CoreOpenResult.Failed -> {
                    _uiState.update { current ->
                        current.copy(
                            isEditingSyncFolder = true,
                            openStatus = OpenStatus.Failed(result.message),
                        )
                    }
                }
            }
        }
    }

    private fun observeEvents() {
        viewModelScope.launch {
            runner.events.collect { event ->
                val description = CoreEventFormatter.describe(event)
                _uiState.update { state ->
                    state.copy(
                        recentEvents = (listOf(description) + state.recentEvents)
                            .take(MAX_RECENT_EVENTS),
                    )
                }
            }
        }
    }

    private fun loadSavedSyncFolder() {
        viewModelScope.launch {
            val saved = try {
                preferences.syncFolderPath.first()
            } catch (_: Throwable) {
                null
            } ?: return@launch
            _uiState.update { state ->
                val untouched = state.isEditingSyncFolder &&
                    state.openStatus == OpenStatus.Idle &&
                    state.syncFolderInput == state.defaultSyncFolder
                if (untouched) state.copy(syncFolderInput = saved) else state
            }
        }
    }

    private fun loadCoreVersion() {
        viewModelScope.launch {
            val version = runner.readCoreVersion() ?: return@launch
            _uiState.update { state ->
                if (state.coreVersion == null) state.copy(coreVersion = version) else state
            }
        }
    }

    override fun onCleared() {
        runner.closeAsync()
        super.onCleared()
    }

    private companion object {
        const val MAX_RECENT_EVENTS = 12
    }
}
