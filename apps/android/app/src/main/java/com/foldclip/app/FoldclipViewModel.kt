package com.foldclip.app

import android.app.Application
import android.net.Uri
import android.os.ParcelFileDescriptor
import androidx.annotation.StringRes
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import com.foldclip.app.R
import com.foldclip.app.core.ClipboardCaptureRegistry
import com.foldclip.app.core.ConfigDraft
import com.foldclip.app.core.CoreEventFormatter
import com.foldclip.app.core.CoreFailureFormatter
import com.foldclip.app.core.CoreOpenResult
import com.foldclip.app.core.CoreResult
import com.foldclip.app.core.FoldclipCore
import com.foldclip.app.core.FoldclipRepository
import com.foldclip.app.core.HistoryUiState
import com.foldclip.app.core.LocalCache
import com.foldclip.app.core.LocalPaths
import com.foldclip.app.core.MemoryTrimmer
import com.foldclip.app.core.ShizukuClipboardBlacklist
import com.foldclip.app.core.ShizukuClipboardEvent
import com.foldclip.app.core.ShizukuClipboardFilter
import com.foldclip.app.core.ShizukuFilterDecision
import com.foldclip.app.core.ShizukuRuntimeState
import com.foldclip.app.core.SnippetsUiState
import com.foldclip.app.core.UNCATEGORIZED_GROUP_ID
import com.foldclip.app.data.FoldclipPreferences
import com.foldclip.app.notification.ClipboardNotificationController
import com.foldclip.app.notification.ClipboardNotificationDisabledReason
import com.foldclip.app.notification.ClipboardNotificationPreview
import com.foldclip.app.notification.ClipboardNotificationService
import com.foldclip.app.notification.ClipboardNotificationState
import com.foldclip.app.notification.ClipboardNotificationStatus
import com.foldclip.app.platform.AllFilesAccess
import com.foldclip.app.platform.AndroidClipboardReader
import com.foldclip.app.platform.AndroidStoragePaths
import com.foldclip.app.platform.ClipboardCaptureOutcome
import com.foldclip.app.platform.ClipboardCapturePipeline
import com.foldclip.app.platform.ClipboardContent
import com.foldclip.app.platform.ClipCopy
import com.foldclip.app.platform.ClipCopyOutcome
import com.foldclip.app.platform.ClipboardWriter
import com.foldclip.app.platform.NotificationPermission
import com.foldclip.app.platform.ShareFiles
import com.foldclip.app.platform.ShizukuClipboardManager
import com.foldclip.app.platform.ThumbnailCache
import com.foldclip.app.platform.withCaptureSession
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import uniffi.foldclip_ffi.ClipKind
import uniffi.foldclip_ffi.ClipSummary
import uniffi.foldclip_ffi.ClipZone
import uniffi.foldclip_ffi.ConfigSnapshot
import uniffi.foldclip_ffi.CoreEvent
import uniffi.foldclip_ffi.HistoryOverview
import uniffi.foldclip_ffi.SearchScope
import uniffi.foldclip_ffi.SnippetGroup
import uniffi.foldclip_ffi.SnippetSummary
import uniffi.foldclip_ffi.SyncFolderStats
import java.io.File

enum class AppTab(@StringRes val label: Int) {
    History(R.string.tab_history),
    Snippets(R.string.tab_snippets),
    Settings(R.string.tab_settings),
}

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

data class ShizukuUiState(
    val runtime: ShizukuRuntimeState = ShizukuRuntimeState(),
    val blacklistInput: String = "",
    val blacklistMessage: String? = null,
)

/** Outcome of the last 保存 config.toml attempt; the UI maps each case to a string. */
sealed interface ConfigFeedback {
    data object Saved : ConfigFeedback
    data object Invalid : ConfigFeedback
    data class Failed(val message: String) : ConfigFeedback
    data object Unavailable : ConfigFeedback
}

data class SettingsUiState(
    val config: ConfigSnapshot? = null,
    val draft: ConfigDraft? = null,
    val stats: SyncFolderStats? = null,
    val reconciling: Boolean = false,
    val rebuildingCache: Boolean = false,
    val configFeedback: ConfigFeedback? = null,
    val shizuku: ShizukuUiState = ShizukuUiState(),
    val notificationEnabled: Boolean = false,
    val notificationPermissionGranted: Boolean = false,
    val notificationRunning: Boolean = false,
    val notificationDisabledReason: ClipboardNotificationDisabledReason? = null,
)

sealed interface ConfirmDialog {
    data class DeleteClip(val clip: ClipSummary) : ConfirmDialog
    data class DeleteSnippet(val path: String, val title: String) : ConfirmDialog
    data class DeleteGroup(val groupId: String, val name: String) : ConfirmDialog
    data object RebuildLocalCache : ConfirmDialog
}

/** Snippet create/edit form; [relativePath] is null while creating. */
data class SnippetEditorState(
    val groupId: String,
    val title: String = "",
    val body: String = "",
    val enabled: Boolean = true,
    val relativePath: String? = null,
    val error: String? = null,
)

/** Group create/rename form; [groupId] is null while creating. */
data class GroupEditorState(
    val groupId: String? = null,
    val name: String = "",
    val enabled: Boolean = true,
    val error: String? = null,
)

data class SaveAsSnippetState(val clip: ClipSummary, val groupId: String, val title: String = "")

data class FoldclipUiState(
    val hasPermission: Boolean = false,
    val permissionRequested: Boolean = false,
    val settingsLaunchFailed: Boolean = false,
    val defaultSyncFolder: String,
    val localCacheDir: String,
    val syncFolderInput: String,
    val inputError: String? = null,
    /** True while an open the user started from the setup screen is in flight. */
    val openingFromSetup: Boolean = false,
    /** True while a confirmed folder switch reopens the Core; the previous session stays on screen. */
    val switchingFolder: Boolean = false,
    val syncFolderSheetVisible: Boolean = false,
    val openStatus: OpenStatus = OpenStatus.Idle,
    val coreVersion: String? = null,
    val recentEvents: List<String> = emptyList(),
    val tab: AppTab = AppTab.History,
    val history: HistoryUiState = HistoryUiState(),
    val snippets: SnippetsUiState = SnippetsUiState(),
    val settings: SettingsUiState = SettingsUiState(),
    val notice: String? = null,
    val undoCapturePath: String? = null,
    val dialog: ConfirmDialog? = null,
    val previewClip: ClipSummary? = null,
    val saveAsSnippet: SaveAsSnippetState? = null,
    val snippetEditor: SnippetEditorState? = null,
    val groupEditor: GroupEditorState? = null,
)

/** One-shot side effects the UI cannot perform from state alone. */
sealed interface UiEffect {
    data class ShareText(val text: String) : UiEffect
    data class ShareImage(val uri: Uri, val mime: String) : UiEffect
}

class FoldclipViewModel(application: Application) : AndroidViewModel(application) {
    private val preferences = FoldclipPreferences(application)
    private val runtime = FoldclipCore.shared
    val repository: FoldclipRepository get() = runtime.repository
    private val defaultSyncFolder = AndroidStoragePaths.defaultSyncFolderPath()
    private val localCacheDir = AndroidStoragePaths.localCacheDir(application)
    private val shareFiles = ShareFiles(application)
    private val shizukuManager = ShizukuClipboardManager(application, ::onShizukuClipboardEvent)
    @Volatile
    private var shizukuBlacklist: Set<String> = emptySet()
    private var shizukuBlacklistLoaded = false

    val thumbnails = ThumbnailCache()
    private val memoryTrimmer = MemoryTrimmer(viewModelScope, onTrim = ::trimMemory)

    private val _uiState = MutableStateFlow(
        FoldclipUiState(
            defaultSyncFolder = defaultSyncFolder,
            localCacheDir = localCacheDir,
            syncFolderInput = defaultSyncFolder,
        ),
    )
    val uiState: StateFlow<FoldclipUiState> = _uiState.asStateFlow()

    private val _effects = MutableSharedFlow<UiEffect>(extraBufferCapacity = 4)
    val effects: SharedFlow<UiEffect> = _effects.asSharedFlow()

    private var searchJob: Job? = null
    private var snippetSearchJob: Job? = null
    private var reconcileJob: Job? = null
    private var captureJob: Job? = null
    private var notificationEnablePending = false

    private var savedSyncFolder: String? = null

    private var autoOpenAttempted = false

    init {
        refreshPermission()
        refreshNotificationPermission()
        observeNotification()
        observeEvents()
        observeShizuku()
        loadSavedSyncFolder()
        loadCoreVersion()
    }

    // ---- Session -------------------------------------------------------------------------------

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
        maybeAutoOpenSavedFolder()
    }

    fun onPermissionRequestHandled(launched: Boolean) {
        _uiState.update { state ->
            state.copy(
                permissionRequested = true,
                settingsLaunchFailed = !launched,
            )
        }
    }

    // ---- Optional notification bar ------------------------------------------------------------

    private fun refreshNotificationPermission() {
        val granted = NotificationPermission.isGranted(getApplication())
        _uiState.update { state ->
            state.copy(settings = state.settings.copy(notificationPermissionGranted = granted))
        }
    }

    private fun observeNotification() {
        viewModelScope.launch {
            preferences.notificationBarEnabled.collectLatest { enabled ->
                _uiState.update { state ->
                    state.copy(settings = state.settings.copy(notificationEnabled = enabled))
                }
                if (enabled && !notificationEnablePending) {
                    when {
                        !NotificationPermission.isGranted(getApplication()) ->
                            disableNotification(ClipboardNotificationDisabledReason.NotificationPermissionMissing)
                        !ClipboardNotificationService.isRunning -> startNotificationService()
                    }
                }
            }
        }
        viewModelScope.launch {
            ClipboardNotificationStatus.state.collectLatest { notificationState ->
                val disabled = notificationState as? ClipboardNotificationState.Disabled
                _uiState.update { state ->
                    state.copy(
                        settings = state.settings.copy(
                            notificationEnabled = if (disabled != null) false else state.settings.notificationEnabled,
                            notificationRunning = notificationState is ClipboardNotificationState.Running,
                            notificationDisabledReason = disabled?.reason,
                        ),
                    )
                }
            }
        }
    }

    /** Settings switch: starts/stops the persistent notification service only on explicit user action. */
    fun setNotificationEnabled(enabled: Boolean) {
        val app = getApplication<Application>()
        if (!enabled) {
            notificationEnablePending = false
            ClipboardNotificationController.stop(app)
            ClipboardNotificationStatus.markStopped()
            _uiState.update { state ->
                state.copy(
                    settings = state.settings.copy(
                        notificationEnabled = false,
                        notificationRunning = false,
                        notificationDisabledReason = null,
                    ),
                )
            }
            viewModelScope.launch { runCatching { preferences.setNotificationBarEnabled(false) } }
            return
        }
        if (!NotificationPermission.isGranted(app)) {
            notificationEnablePending = true
            _uiState.update { state ->
                state.copy(settings = state.settings.copy(notificationPermissionGranted = false))
            }
            val launched = NotificationPermission.openSettings(app)
            if (launched) {
                ClipboardNotificationStatus.markDisabled(
                    ClipboardNotificationDisabledReason.NotificationPermissionMissing,
                )
            } else {
                notificationEnablePending = false
                ClipboardNotificationStatus.markDisabled(
                    ClipboardNotificationDisabledReason.NotificationPermissionMissing,
                )
                showNotice(getApplication<Application>().getString(R.string.settings_notification_launch_failed))
            }
            return
        }
        notificationEnablePending = false
        _uiState.update { state ->
            state.copy(
                settings = state.settings.copy(
                    notificationEnabled = true,
                    notificationPermissionGranted = true,
                ),
            )
        }
        viewModelScope.launch { runCatching { preferences.setNotificationBarEnabled(true) } }
        startNotificationService()
    }

    private fun startNotificationService() {
        val app = getApplication<Application>()
        if (ClipboardNotificationService.isRunning) return
        if (!ClipboardNotificationController.start(app)) {
            _uiState.update { state ->
                state.copy(
                    settings = state.settings.copy(notificationEnabled = false, notificationRunning = false),
                )
            }
            viewModelScope.launch { runCatching { preferences.setNotificationBarEnabled(false) } }
        }
    }

    private fun disableNotification(reason: ClipboardNotificationDisabledReason) {
        val app = getApplication<Application>()
        notificationEnablePending = false
        ClipboardNotificationController.stop(app)
        ClipboardNotificationStatus.markDisabled(reason)
        _uiState.update { state ->
            state.copy(
                settings = state.settings.copy(
                    notificationEnabled = false,
                    notificationRunning = false,
                    notificationDisabledReason = reason,
                ),
            )
        }
        viewModelScope.launch { runCatching { preferences.setNotificationBarEnabled(false) } }
    }

    private fun handleNotificationResume() {
        val app = getApplication<Application>()
        val granted = NotificationPermission.isGranted(app)
        _uiState.update { state ->
            state.copy(settings = state.settings.copy(notificationPermissionGranted = granted))
        }
        if (notificationEnablePending) {
            notificationEnablePending = false
            if (granted) {
                _uiState.update { state ->
                    state.copy(
                        settings = state.settings.copy(
                            notificationEnabled = true,
                            notificationPermissionGranted = true,
                        ),
                    )
                }
                viewModelScope.launch { runCatching { preferences.setNotificationBarEnabled(true) } }
                startNotificationService()
            } else {
                ClipboardNotificationStatus.markDisabled(
                    ClipboardNotificationDisabledReason.NotificationPermissionMissing,
                )
            }
            return
        }
        val enabled = _uiState.value.settings.notificationEnabled
        if (enabled) {
            when {
                !granted -> disableNotification(
                    ClipboardNotificationDisabledReason.NotificationPermissionMissing,
                )
                !ClipboardNotificationService.isRunning -> startNotificationService()
            }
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

    /** Switching keeps every file in the old folder; only the Local Cache is rebuilt for the new one. */
    fun openSyncFolderSheet() {
        _uiState.update { state ->
            if (state.openStatus is OpenStatus.Opening) return@update state
            val currentPath = (state.openStatus as? OpenStatus.Open)?.syncFolderPath
                ?: state.syncFolderInput
            state.copy(
                syncFolderSheetVisible = true,
                syncFolderInput = currentPath,
                inputError = null,
            )
        }
    }

    fun dismissSyncFolderSheet() {
        _uiState.update { it.copy(syncFolderSheetVisible = false, inputError = null) }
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

        // A switch keeps the open session on screen (under a scrim) instead of bouncing to setup.
        val switching = state.openStatus is OpenStatus.Open
        _uiState.update {
            it.copy(
                syncFolderInput = normalizedPath,
                inputError = null,
                syncFolderSheetVisible = false,
                switchingFolder = switching,
                openingFromSetup = !switching,
                openStatus = if (switching) it.openStatus else OpenStatus.Opening,
            )
        }
        viewModelScope.launch {
            openSession(normalizedPath, rebuildCache = switching, persist = true)
        }
    }

    private suspend fun openSession(syncFolderPath: String, rebuildCache: Boolean, persist: Boolean) {
        when (val result = runtime.open(syncFolderPath, localCacheDir, beforeOpen = { if (rebuildCache) rebuildCacheDir() })) {
            is CoreOpenResult.Opened -> {
                if (persist) {
                    try {
                        preferences.setSyncFolderPath(result.syncFolderPath)
                    } catch (_: Throwable) {
                        // Persistence is best effort; the session is already open and usable.
                    }
                }
                _uiState.update { current ->
                    current.copy(
                        openingFromSetup = false,
                        switchingFolder = false,
                        openStatus = OpenStatus.Open(
                            syncFolderPath = result.syncFolderPath,
                            cacheDirPath = result.cacheDirPath,
                            coreVersion = result.coreVersion,
                        ),
                        coreVersion = result.coreVersion,
                        history = current.history.reset(),
                    )
                }
                reconcileNow()
                refreshAll()
            }

            is CoreOpenResult.Failed -> {
                // After a failed switch the previous session is gone too, so setup owns the retry.
                _uiState.update { current ->
                    current.copy(
                        openingFromSetup = false,
                        switchingFolder = false,
                        openStatus = OpenStatus.Failed(result.message),
                    )
                }
            }
        }
    }

    private fun rebuildCacheDir() {
        LocalCache.rebuild(File(localCacheDir))
    }

    // ---- Lifecycle -----------------------------------------------------------------------------

    /** ON_RESUME: permission may have changed and the Sync Folder may have moved on while away. */
    fun onResume() {
        refreshPermission()
        shizukuManager.refresh()
        handleNotificationResume()
        if (_uiState.value.openStatus is OpenStatus.Open) reconcileNow()
    }

    fun onForeground() = memoryTrimmer.onAppForegrounded()

    fun onBackground() = memoryTrimmer.onAppBackgrounded()

    fun onTrimMemory() {
        thumbnails.clear()
        memoryTrimmer.trimNow()
    }

    private suspend fun trimMemory() {
        thumbnails.clear()
        repository.trimMemory()
    }

    /** Manual reconcile from Settings; coalesces with the ON_RESUME request. */
    fun reconcileNow() {
        if (reconcileJob?.isActive == true) return
        if (_uiState.value.openStatus !is OpenStatus.Open) return
        reconcileJob = viewModelScope.launch {
            _uiState.update { it.copy(settings = it.settings.copy(reconciling = true)) }
            try {
                when (val result = repository.reconcile()) {
                    is CoreResult.Failed -> showNotice("Reconcile 失败：${result.message}")
                    is CoreResult.Unavailable -> showNotice("Sync Folder 尚未打开")
                    is CoreResult.Ok -> Unit
                }
            } finally {
                _uiState.update { it.copy(settings = it.settings.copy(reconciling = false)) }
            }
            refreshAll()
        }
    }

    // ---- Tabs ----------------------------------------------------------------------------------

    fun selectTab(tab: AppTab) {
        _uiState.update { it.copy(tab = tab) }
        when (tab) {
            AppTab.Snippets -> viewModelScope.launch { refreshSnippets() }
            AppTab.Settings -> {
                shizukuManager.refresh()
                viewModelScope.launch { refreshSettings() }
            }
            AppTab.History -> Unit
        }
    }

    fun consumeNotice() {
        _uiState.update { it.copy(notice = null, undoCapturePath = null) }
    }

    private fun showNotice(message: String) {
        _uiState.update { it.copy(notice = message, undoCapturePath = null) }
    }

    /**
     * Channel 1: capture whatever is on the clipboard when the main window gains focus, unless
     * the app itself just copied it. Skipped while dialogs own the screen so undo/save flows win.
     */
    fun onWindowFocusGained() {
        val state = _uiState.value
        if (!state.hasPermission || state.openStatus !is OpenStatus.Open) return
        if (state.dialog != null || state.previewClip != null || state.saveAsSnippet != null ||
            state.snippetEditor != null || state.groupEditor != null
        ) {
            return
        }
        if (captureJob?.isActive == true) return
        val content = AndroidClipboardReader.read(getApplication())
        if (content !is ClipboardContent.Text && content !is ClipboardContent.Image) return
        captureJob = viewModelScope.launch {
            val captured = try {
                runtime.withOpenSession { repository ->
                    ClipboardCapturePipeline.captureClipboardContent(getApplication(), content, repository)
                }
            } catch (e: CancellationException) {
                throw e
            } catch (t: Throwable) {
                ClipboardCaptureOutcome.Failed(CoreFailureFormatter.describe(t))
            }
            val outcome = captured ?: return@launch
            when (outcome) {
                is ClipboardCaptureOutcome.Written -> _uiState.update {
                    it.copy(notice = "已自动存入历史", undoCapturePath = outcome.relativePath)
                }

                is ClipboardCaptureOutcome.SkippedPinned -> showNotice("相同内容已固定，未重复存入")
                is ClipboardCaptureOutcome.TooLarge -> {
                    val limitMb = outcome.maxBytes / (1024L * 1024L)
                    showNotice(
                        if (outcome.image) "图片超过 ${limitMb} MB 上限，未存入历史"
                        else "文本超过 ${limitMb} MB 上限，未存入历史",
                    )
                }

                is ClipboardCaptureOutcome.Failed -> showNotice("存入历史失败：${outcome.message}")
                ClipboardCaptureOutcome.UnsupportedContent -> showNotice("剪贴板图片地址不受支持")
                ClipboardCaptureOutcome.Empty,
                ClipboardCaptureOutcome.Sensitive,
                ClipboardCaptureOutcome.SelfWrite,
                ClipboardCaptureOutcome.Duplicate,
                -> Unit
            }
        }
    }

    /** Undo action for the capture snackbar; deletion always goes through CoreEngine. */
    fun undoCapturedClip(relativePath: String) {
        viewModelScope.launch {
            val result = runtime.withOpenSession { repository -> repository.deleteClip(relativePath) }
            when (result) {
                is CoreResult.Ok -> showNotice("已撤回")
                is CoreResult.Failed -> showNotice("撤回失败：${result.message}")
                CoreResult.Unavailable,
                null,
                -> showNotice("Sync Folder 尚未打开")
            }
        }
    }

    // ---- Data refresh --------------------------------------------------------------------------

    private suspend fun refreshAll() {
        refreshHistory()
        refreshSnippets()
        refreshSettings()
    }

    /** Retry behind the shared ErrorState after a failed first load or search. */
    fun retryHistoryLoad() {
        viewModelScope.launch { refreshHistory() }
    }

    fun retrySnippetsLoad() {
        viewModelScope.launch { refreshSnippets() }
    }

    private suspend fun refreshHistory() {
        _uiState.update { it.copy(history = it.history.copy(loading = it.history.overview == null)) }
        when (val result = repository.historyOverview()) {
            is CoreResult.Ok -> {
                _uiState.update { it.copy(history = it.history.withOverview(result.value)) }
                showLatestClipPreview(result.value)
            }
            is CoreResult.Failed -> _uiState.update { it.copy(history = it.history.copy(loading = false, error = result.message)) }
            CoreResult.Unavailable -> _uiState.update { it.copy(history = HistoryUiState()) }
        }
        val state = _uiState.value.history
        if (state.isSearching) runSearch(state.query)
    }

    /** Keeps the optional notification-bar entry's text in step with the newest clip. */
    private fun showLatestClipPreview(overview: HistoryOverview) {
        val preview = ClipboardNotificationPreview.of(
            ClipCopy.latestClip(overview),
            getApplication<Application>().getString(R.string.notification_bar_image_preview),
        )
        ClipboardNotificationController.showPreview(getApplication(), preview)
    }

    private suspend fun refreshSnippets() {
        val groups = repository.listSnippetGroups()
        val snippets = repository.listSnippetSummaries()
        if (groups is CoreResult.Ok && snippets is CoreResult.Ok) {
            _uiState.update { it.copy(snippets = it.snippets.withCatalog(groups.value, snippets.value)) }
        } else {
            val failure = groups as? CoreResult.Failed ?: snippets as? CoreResult.Failed
            _uiState.update { it.copy(snippets = it.snippets.copy(loading = false, error = failure?.message)) }
        }
        val query = _uiState.value.snippets.query
        if (query.isNotBlank()) runSnippetSearch(query)
    }

    private suspend fun refreshSettings() {
        val config = repository.config()
        val stats = repository.stats()
        _uiState.update { current ->
            current.copy(
                settings = current.settings.copy(
                    config = (config as? CoreResult.Ok)?.value,
                    draft = if (config is CoreResult.Ok) ConfigDraft.from(config.value.config) else current.settings.draft,
                    stats = (stats as? CoreResult.Ok)?.value,
                ),
            )
        }
    }

    // ---- Optional Shizuku background listener ------------------------------------------------

    private fun observeShizuku() {
        viewModelScope.launch {
            try {
                preferences.shizukuEnabled.collect { enabled -> shizukuManager.setEnabled(enabled) }
            } catch (e: CancellationException) {
                throw e
            } catch (_: Throwable) {
                // Local preference failure leaves the optional listener off.
            }
        }
        viewModelScope.launch {
            try {
                preferences.shizukuBlacklist.collect { packages ->
                    shizukuBlacklist = packages
                    if (!shizukuBlacklistLoaded) {
                        shizukuBlacklistLoaded = true
                        val serialized = ShizukuClipboardBlacklist.serialize(packages)
                        _uiState.update { state ->
                            state.copy(
                                settings = state.settings.copy(
                                    shizuku = state.settings.shizuku.copy(blacklistInput = serialized),
                                ),
                            )
                        }
                    }
                }
            } catch (e: CancellationException) {
                throw e
            } catch (_: Throwable) {
                // Blacklist stays empty; captures remain silently skipped only by the other filters.
            }
        }
        viewModelScope.launch {
            shizukuManager.state.collect { runtime -> updateShizukuRuntime(runtime) }
        }
    }

    private fun updateShizukuRuntime(runtime: ShizukuRuntimeState) {
        _uiState.update { current ->
            val previousReason = current.settings.shizuku.runtime.degradedReason
            val updated = current.copy(
                settings = current.settings.copy(
                    shizuku = current.settings.shizuku.copy(runtime = runtime),
                ),
            )
            val reason = runtime.degradedReason
            if (reason != null && reason != previousReason) {
                updated.copy(
                    recentEvents = (listOf("Shizuku 降级：$reason") + updated.recentEvents).take(MAX_RECENT_EVENTS),
                )
            } else {
                updated
            }
        }
    }

    fun setShizukuEnabled(enabled: Boolean) {
        viewModelScope.launch {
            try {
                preferences.setShizukuEnabled(enabled)
            } catch (_: Throwable) {
                // Ignore local write failure; the switch reflects persisted state.
            }
        }
    }

    fun authorizeShizuku() {
        shizukuManager.requestPermission()
    }

    fun reconnectShizuku() {
        shizukuManager.reconnect()
    }

    fun onShizukuBlacklistInputChanged(value: String) {
        _uiState.update { state ->
            state.copy(
                settings = state.settings.copy(
                    shizuku = state.settings.shizuku.copy(blacklistInput = value, blacklistMessage = null),
                ),
            )
        }
    }

    fun saveShizukuBlacklist() {
        val raw = _uiState.value.settings.shizuku.blacklistInput
        val packages = ShizukuClipboardBlacklist.parse(raw)
        val normalized = ShizukuClipboardBlacklist.serialize(packages)
        val rawLineCount = raw.lineSequence().map { it.trim() }.count { it.isNotEmpty() }
        val ignoredCount = (rawLineCount - packages.size).coerceAtLeast(0)
        _uiState.update { state ->
            state.copy(
                settings = state.settings.copy(
                    shizuku = state.settings.shizuku.copy(blacklistInput = normalized, blacklistMessage = null),
                ),
            )
        }
        viewModelScope.launch {
            try {
                preferences.setShizukuBlacklist(packages)
                shizukuBlacklist = packages
                val message = when {
                    packages.isEmpty() -> "已清空本地黑名单"
                    ignoredCount > 0 -> "已保存 ${packages.size} 个包名，已忽略 $ignoredCount 个重复或无效项"
                    else -> "已保存 ${packages.size} 个包名"
                }
                _uiState.update { state ->
                    state.copy(
                        settings = state.settings.copy(
                            shizuku = state.settings.shizuku.copy(blacklistMessage = message),
                        ),
                    )
                }
            } catch (_: Throwable) {
                _uiState.update { state ->
                    state.copy(
                        settings = state.settings.copy(
                            shizuku = state.settings.shizuku.copy(blacklistMessage = "保存失败，请重试"),
                        ),
                    )
                }
            }
        }
    }

    private fun onShizukuClipboardEvent(event: ShizukuClipboardEvent, imageFd: ParcelFileDescriptor?): Boolean {
        val decision = ShizukuClipboardFilter.evaluate(event, shizukuBlacklist) { fingerprint ->
            ClipboardCaptureRegistry.guard.isSelfWrite(fingerprint)
        }
        val capture: suspend (FoldclipRepository) -> ClipboardCaptureOutcome
        when (decision) {
            is ShizukuFilterDecision.CaptureText -> {
                closeQuietly(imageFd)
                capture = { repository -> ClipboardCapturePipeline.captureText(decision.text, repository) }
            }

            is ShizukuFilterDecision.CaptureImage -> {
                if (imageFd != null) {
                    capture = { repository ->
                        ClipboardCapturePipeline.captureImageFd(decision.uri, decision.mimeType, imageFd, repository)
                    }
                } else {
                    val uri = Uri.parse(decision.uri)
                    capture = { repository ->
                        ClipboardCapturePipeline.captureImage(getApplication(), uri, repository)
                    }
                }
            }

            else -> return false
        }
        if (!viewModelScope.isActive) {
            closeQuietly(imageFd)
            return false
        }
        viewModelScope.launch {
            try {
                withCaptureSession(getApplication()) { repository -> capture(repository) }
            } catch (e: CancellationException) {
                throw e
            } catch (_: Throwable) {
                // Silent degradation: fall back to channels 1-3 without interrupting the user.
            } finally {
                closeQuietly(imageFd)
            }
        }
        return true
    }

    private fun closeQuietly(fd: ParcelFileDescriptor?) {
        if (fd == null) return
        runCatching { fd.close() }
    }

    private fun observeEvents() {
        viewModelScope.launch {
            runtime.events.collectLatest { event ->
                recordEvent(event)
                // The core emits while it is still mutating; a short delay coalesces bursts.
                delay(EVENT_REFRESH_DEBOUNCE_MS)
                refreshAll()
            }
        }
    }

    private fun recordEvent(event: CoreEvent) {
        val description = CoreEventFormatter.describe(event)
        _uiState.update { state ->
            state.copy(
                recentEvents = (listOf(description) + state.recentEvents).take(MAX_RECENT_EVENTS),
                snippets = if (event is CoreEvent.ConflictDetected) {
                    state.snippets.copy(conflictPaths = state.snippets.conflictPaths + event.relativePath)
                } else {
                    state.snippets
                },
            )
        }
    }

    // ---- History -------------------------------------------------------------------------------

    fun onHistoryQueryChanged(query: String) {
        searchJob?.cancel()
        _uiState.update { it.copy(history = it.history.copy(query = query, searching = query.isNotBlank())) }
        if (query.isBlank()) {
            _uiState.update { it.copy(history = it.history.copy(searchResults = null, searching = false)) }
            return
        }
        searchJob = viewModelScope.launch {
            delay(SEARCH_DEBOUNCE_MS)
            runSearch(query)
        }
    }

    private suspend fun runSearch(query: String) {
        if (query.isBlank()) return
        when (val result = repository.search(query)) {
            is CoreResult.Ok -> _uiState.update {
                if (it.history.query == query) it.copy(history = it.history.copy(searchResults = result.value, searching = false)) else it
            }
            is CoreResult.Failed -> _uiState.update {
                if (it.history.query == query) it.copy(history = it.history.copy(searching = false, error = result.message)) else it
            }
            CoreResult.Unavailable -> Unit
        }
    }

    fun toggleFoldGroup(index: UInt) {
        val history = _uiState.value.history
        val expanding = index !in history.expandedGroups
        _uiState.update { it.copy(history = it.history.toggleGroup(index)) }
        if (expanding && index !in history.groupClips && index !in history.loadingGroups) {
            viewModelScope.launch {
                _uiState.update { it.copy(history = it.history.copy(loadingGroups = it.history.loadingGroups + index)) }
                when (val result = repository.foldGroupClips(index)) {
                    is CoreResult.Ok -> _uiState.update {
                        it.copy(history = it.history.copy(groupClips = it.history.groupClips + (index to result.value), loadingGroups = it.history.loadingGroups - index))
                    }
                    else -> _uiState.update {
                        it.copy(history = it.history.copy(loadingGroups = it.history.loadingGroups - index, error = (result as? CoreResult.Failed)?.message))
                    }
                }
            }
        }
    }

    fun copyClipText(clip: ClipSummary) {
        viewModelScope.launch {
            when (val outcome = ClipCopy.text(getApplication(), repository, clip.relativePath, moveToTopOnPaste())) {
                is ClipCopyOutcome.Copied -> showNotice("已复制")
                is ClipCopyOutcome.Failed -> showNotice("复制失败：${outcome.message}")
                ClipCopyOutcome.Unavailable -> showNotice("Sync Folder 尚未打开")
                ClipCopyOutcome.NoClips -> showNotice("还没有可复制的剪贴内容")
            }
        }
    }

    fun copyClipImage(clip: ClipSummary) {
        viewModelScope.launch {
            when (val outcome = ClipCopy.image(getApplication(), shareFiles, repository, clip.relativePath, moveToTopOnPaste())) {
                is ClipCopyOutcome.Copied -> showNotice("已复制图片")
                is ClipCopyOutcome.Failed -> showNotice("复制图片失败：${outcome.message}")
                ClipCopyOutcome.Unavailable -> showNotice("Sync Folder 尚未打开")
                ClipCopyOutcome.NoClips -> showNotice("还没有可复制的剪贴内容")
            }
        }
    }

    private fun moveToTopOnPaste(): Boolean =
        _uiState.value.settings.config?.config?.history?.moveToTopOnPaste ?: true

    fun copySnippetText(summary: SnippetSummary) {
        viewModelScope.launch {
            when (val result = repository.loadSnippetText(summary.relativePath)) {
                is CoreResult.Ok -> {
                    ClipboardWriter.copyText(getApplication(), result.value)
                    showNotice("已复制片段")
                }

                is CoreResult.Failed -> showNotice("复制失败：${result.message}")
                CoreResult.Unavailable -> showNotice("Sync Folder 尚未打开")
            }
        }
    }

    fun togglePin(clip: ClipSummary) {
        viewModelScope.launch {
            val result = if (clip.zone == ClipZone.PINNED) repository.unpinClip(clip.relativePath) else repository.pinClip(clip.relativePath)
            reportMutation(result, if (clip.zone == ClipZone.PINNED) "已取消固定" else "已固定")
        }
    }

    fun shareClip(clip: ClipSummary) {
        viewModelScope.launch {
            if (clip.kind == ClipKind.IMAGE) {
                when (val result = repository.imageForCopy(clip.relativePath, moveToTopOnPaste = false)) {
                    is CoreResult.Ok -> emitImageShare(result.value.first, result.value.second)
                    is CoreResult.Failed -> showNotice("分享失败：${result.message}")
                    CoreResult.Unavailable -> Unit
                }
            } else {
                when (val result = repository.loadClipText(clip.relativePath)) {
                    is CoreResult.Ok -> _effects.emit(UiEffect.ShareText(result.value))
                    is CoreResult.Failed -> showNotice("分享失败：${result.message}")
                    CoreResult.Unavailable -> Unit
                }
            }
        }
    }

    private suspend fun emitImageShare(bytes: ByteArray, relativePath: String) {
        val shared = runCatching { shareFiles.writeImage(relativePath, bytes) }
        if (shared.isSuccess) {
            val uri = shared.getOrThrow()
            _effects.emit(UiEffect.ShareImage(uri.uri, uri.mime))
        } else {
            showNotice("分享失败：${shared.exceptionOrNull()?.message ?: "未知错误"}")
        }
    }

    fun openPreview(clip: ClipSummary) {
        _uiState.update { it.copy(previewClip = clip) }
    }

    fun dismissPreview() {
        _uiState.update { it.copy(previewClip = null) }
    }

    fun saveAsSnippet(clip: ClipSummary) {
        val firstGroup = _uiState.value.snippets.groups.firstOrNull { it.id != UNCATEGORIZED_GROUP_ID }
            ?: _uiState.value.snippets.groups.firstOrNull()
        if (firstGroup == null) {
            showNotice("请先在「片段」页创建一个 Snippet Group")
            return
        }
        _uiState.update { it.copy(saveAsSnippet = SaveAsSnippetState(clip, firstGroup.id)) }
    }

    fun onSaveAsSnippetGroupChanged(groupId: String) {
        _uiState.update { state ->
            state.copy(saveAsSnippet = state.saveAsSnippet?.copy(groupId = groupId))
        }
    }

    fun onSaveAsSnippetTitleChanged(title: String) {
        _uiState.update { state ->
            state.copy(saveAsSnippet = state.saveAsSnippet?.copy(title = title))
        }
    }

    fun dismissSaveAsSnippet() {
        _uiState.update { it.copy(saveAsSnippet = null) }
    }

    fun confirmSaveAsSnippet() {
        val draft = _uiState.value.saveAsSnippet ?: return
        _uiState.update { it.copy(saveAsSnippet = null) }
        viewModelScope.launch {
            reportMutation(repository.saveTextAsSnippet(draft.clip.relativePath, draft.groupId, draft.title), "已保存为片段")
            if (_uiState.value.tab == AppTab.Snippets) refreshSnippets()
        }
    }

    // ---- Snippets ------------------------------------------------------------------------------

    fun onSnippetQueryChanged(query: String) {
        snippetSearchJob?.cancel()
        _uiState.update {
            it.copy(snippets = it.snippets.copy(query = query, searchResults = null))
        }
        if (query.isBlank()) return
        snippetSearchJob = viewModelScope.launch {
            delay(SEARCH_DEBOUNCE_MS)
            runSnippetSearch(query)
        }
    }

    private suspend fun runSnippetSearch(query: String) {
        if (query.isBlank()) return
        when (val result = repository.search(query, SearchScope.SNIPPETS_ONLY, SNIPPET_SEARCH_LIMIT)) {
            is CoreResult.Ok -> _uiState.update { it.copy(snippets = it.snippets.withSearchResults(query, result.value.snippets)) }
            is CoreResult.Failed -> _uiState.update {
                it.copy(snippets = it.snippets.withSearchResults(query, emptyList()).copy(error = result.message))
            }
            CoreResult.Unavailable -> Unit
        }
    }

    fun toggleSnippetGroupCollapsed(groupId: String) {
        _uiState.update { it.copy(snippets = it.snippets.toggleGroup(groupId)) }
    }

    fun setSnippetEnabled(path: String, enabled: Boolean) {
        viewModelScope.launch {
            reportMutation(repository.updateSnippet(path, title = null, body = null, enabled = enabled), null)
        }
    }

    fun moveSnippet(path: String, up: Boolean) {
        val snippets = _uiState.value.snippets
        val snippet = snippets.snippets.firstOrNull { it.relativePath == path } ?: return
        val items = snippets.snippetsIn(snippet.groupId)
        val from = items.indexOfFirst { it.relativePath == path }
        val to = if (up) from - 1 else from + 1
        if (from < 0 || to !in items.indices) return
        viewModelScope.launch {
            reportMutation(repository.moveSnippet(snippet.groupId, path, from.toUInt(), to.toUInt()), null)
        }
    }

    fun openNewSnippet(groupId: String) {
        _uiState.update { it.copy(snippetEditor = SnippetEditorState(groupId = groupId)) }
    }

    fun openSnippetEditorBySummary(summary: SnippetSummary) {
        viewModelScope.launch {
            when (val result = repository.readSnippet(summary.relativePath)) {
                is CoreResult.Ok -> {
                    val snippet = result.value
                    _uiState.update {
                        it.copy(
                            snippetEditor = SnippetEditorState(
                                groupId = snippet.summary.groupId,
                                title = snippet.summary.title,
                                body = snippet.body,
                                enabled = snippet.summary.enabled,
                                relativePath = snippet.summary.relativePath,
                            ),
                        )
                    }
                }
                is CoreResult.Failed -> showNotice("打开片段失败：${result.message}")
                CoreResult.Unavailable -> showNotice("Sync Folder 尚未打开")
            }
        }
    }

    fun onSnippetEditorTitleChanged(title: String) {
        _uiState.update { it.copy(snippetEditor = it.snippetEditor?.copy(title = title, error = null)) }
    }

    fun onSnippetEditorBodyChanged(body: String) {
        _uiState.update { it.copy(snippetEditor = it.snippetEditor?.copy(body = body, error = null)) }
    }

    fun onSnippetEditorEnabledChanged(enabled: Boolean) {
        _uiState.update { it.copy(snippetEditor = it.snippetEditor?.copy(enabled = enabled, error = null)) }
    }

    fun dismissSnippetEditor() {
        _uiState.update { it.copy(snippetEditor = null) }
    }

    fun saveSnippetEditor() {
        val editor = _uiState.value.snippetEditor ?: return
        if (editor.body.isBlank()) {
            _uiState.update { it.copy(snippetEditor = editor.copy(error = "片段内容不能为空")) }
            return
        }
        _uiState.update { it.copy(snippetEditor = null) }
        viewModelScope.launch {
            val result = if (editor.relativePath == null) {
                repository.createSnippet(editor.groupId, editor.title, editor.body)
            } else {
                repository.updateSnippet(editor.relativePath!!, editor.title.trim(), editor.body, editor.enabled)
            }
            reportMutation(result, "已保存片段")
        }
    }

    fun openNewGroup() {
        _uiState.update { it.copy(groupEditor = GroupEditorState()) }
    }

    fun openGroupEditor(group: SnippetGroup) {
        _uiState.update {
            it.copy(groupEditor = GroupEditorState(groupId = group.id, name = group.name, enabled = group.enabled))
        }
    }

    fun onGroupNameChanged(name: String) {
        _uiState.update { it.copy(groupEditor = it.groupEditor?.copy(name = name, error = null)) }
    }

    fun onGroupEnabledChanged(enabled: Boolean) {
        _uiState.update { it.copy(groupEditor = it.groupEditor?.copy(enabled = enabled, error = null)) }
    }

    fun dismissGroupEditor() {
        _uiState.update { it.copy(groupEditor = null) }
    }

    fun saveGroupEditor() {
        val editor = _uiState.value.groupEditor ?: return
        val name = editor.name.trim()
        if (name.isEmpty()) {
            _uiState.update { it.copy(groupEditor = editor.copy(error = "分组名称不能为空")) }
            return
        }
        _uiState.update { it.copy(groupEditor = null) }
        viewModelScope.launch {
            val result = if (editor.groupId == null) {
                repository.createSnippetGroup(name)
            } else {
                repository.renameSnippetGroup(editor.groupId!!, name).also { setSnippetGroupEnabledSync(editor.groupId!!, editor.enabled) }
            }
            reportMutation(result, "已保存分组")
        }
    }

    private suspend fun setSnippetGroupEnabledSync(groupId: String, enabled: Boolean) {
        repository.setSnippetGroupEnabled(groupId, enabled)
    }

    fun setSnippetGroupEnabled(groupId: String, enabled: Boolean) {
        viewModelScope.launch {
            reportMutation(repository.setSnippetGroupEnabled(groupId, enabled), null)
        }
    }

    fun moveGroup(groupId: String, up: Boolean) {
        val items = _uiState.value.snippets.groups.filter { it.id != UNCATEGORIZED_GROUP_ID }
        val from = items.indexOfFirst { it.id == groupId }
        val to = if (up) from - 1 else from + 1
        if (from < 0 || to !in items.indices) return
        viewModelScope.launch {
            reportMutation(repository.moveSnippetGroup(groupId, from.toUInt(), to.toUInt()), null)
        }
    }

    // ---- Deletions & confirmations -------------------------------------------------------------

    fun requestDeleteClip(clip: ClipSummary) {
        _uiState.update { it.copy(dialog = ConfirmDialog.DeleteClip(clip)) }
    }

    fun requestDeleteSnippet(snippet: SnippetSummary) {
        _uiState.update { it.copy(dialog = ConfirmDialog.DeleteSnippet(snippet.relativePath, snippet.title)) }
    }

    fun requestDeleteGroup(group: SnippetGroup) {
        _uiState.update { it.copy(dialog = ConfirmDialog.DeleteGroup(group.id, group.name)) }
    }

    fun requestRebuildCache() {
        _uiState.update { it.copy(dialog = ConfirmDialog.RebuildLocalCache) }
    }

    fun dismissDialog() {
        _uiState.update { it.copy(dialog = null) }
    }

    fun confirmDialog() {
        val dialog = _uiState.value.dialog ?: return
        _uiState.update { it.copy(dialog = null) }
        when (dialog) {
            is ConfirmDialog.DeleteClip -> viewModelScope.launch {
                reportMutation(repository.deleteClip(dialog.clip.relativePath), "已删除")
            }
            is ConfirmDialog.DeleteSnippet -> viewModelScope.launch {
                reportMutation(repository.deleteSnippet(dialog.path), "已删除片段")
            }
            is ConfirmDialog.DeleteGroup -> viewModelScope.launch {
                reportMutation(repository.deleteSnippetGroup(dialog.groupId), "已删除分组")
            }
            ConfirmDialog.RebuildLocalCache -> rebuildLocalCache()
        }
    }

    private fun rebuildLocalCache() {
        val open = _uiState.value.openStatus as? OpenStatus.Open ?: return
        _uiState.update { it.copy(settings = it.settings.copy(rebuildingCache = true)) }
        viewModelScope.launch {
            try {
                openSession(open.syncFolderPath, rebuildCache = true, persist = false)
            } finally {
                _uiState.update { it.copy(settings = it.settings.copy(rebuildingCache = false)) }
            }
        }
    }

    // ---- Settings / config ---------------------------------------------------------------------

    fun onDraftChanged(draft: ConfigDraft) {
        _uiState.update { it.copy(settings = it.settings.copy(draft = draft, configFeedback = null)) }
    }

    fun toggleMoveToTopOnPaste(enabled: Boolean) {
        _uiState.update { state ->
            state.copy(settings = state.settings.copy(draft = state.settings.draft?.copy(moveToTopOnPaste = enabled), configFeedback = null))
        }
    }

    fun saveConfig() {
        val settings = _uiState.value.settings
        val schema = settings.config?.config?.schema ?: return
        val validation = settings.draft?.validation(schema) ?: return
        if (!validation.isValid) {
            _uiState.update { it.copy(settings = it.settings.copy(configFeedback = ConfigFeedback.Invalid)) }
            return
        }
        viewModelScope.launch {
            when (val result = repository.updateConfig(validation.config!!)) {
                is CoreResult.Ok -> {
                    _uiState.update {
                        it.copy(
                            settings = it.settings.copy(config = result.value, draft = ConfigDraft.from(result.value.config), configFeedback = ConfigFeedback.Saved),
                        )
                    }
                    refreshHistory()
                }
                is CoreResult.Failed -> _uiState.update { it.copy(settings = it.settings.copy(configFeedback = ConfigFeedback.Failed(result.message))) }
                CoreResult.Unavailable -> _uiState.update { it.copy(settings = it.settings.copy(configFeedback = ConfigFeedback.Unavailable)) }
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
            savedSyncFolder = saved
            _uiState.update { state ->
                val untouched = state.openStatus == OpenStatus.Idle &&
                    state.syncFolderInput == state.defaultSyncFolder
                if (untouched) state.copy(syncFolderInput = saved) else state
            }
            maybeAutoOpenSavedFolder()
        }
    }

    /**
     * Cold start opens the saved Sync Folder directly, so the setup screen is only shown for first
     * run or a failed open. One attempt per process; skipped while the user is typing a path.
     */
    private fun maybeAutoOpenSavedFolder() {
        val saved = savedSyncFolder ?: return
        val state = _uiState.value
        if (!state.hasPermission || autoOpenAttempted || state.openStatus != OpenStatus.Idle) return
        if (state.syncFolderInput != saved && state.syncFolderInput != state.defaultSyncFolder) return
        autoOpenAttempted = true
        _uiState.update { it.copy(syncFolderInput = saved, openStatus = OpenStatus.Opening) }
        viewModelScope.launch { openSession(saved, rebuildCache = false, persist = true) }
    }

    private fun loadCoreVersion() {
        viewModelScope.launch {
            val version = runtime.readCoreVersion() ?: return@launch
            _uiState.update { state ->
                if (state.coreVersion == null) state.copy(coreVersion = version) else state
            }
        }
    }

    override fun onCleared() {
        shizukuManager.close()
        runtime.closeAsync()
        super.onCleared()
    }

    private fun reportMutation(result: CoreResult<*>, successMessage: String?) {
        when (result) {
            is CoreResult.Ok -> if (successMessage != null) showNotice(successMessage)
            is CoreResult.Failed -> showNotice("操作失败：${result.message}")
            CoreResult.Unavailable -> showNotice("Sync Folder 尚未打开")
        }
    }

    private companion object {
        const val MAX_RECENT_EVENTS = 12
        const val SEARCH_DEBOUNCE_MS = 250L
        const val SNIPPET_SEARCH_LIMIT = 100u
        const val EVENT_REFRESH_DEBOUNCE_MS = 150L
    }
}
