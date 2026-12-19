package com.foldclip.app.notification

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

enum class ClipboardNotificationDisabledReason {
    NotificationPermissionMissing,
    ServiceStartFailed,
}

sealed interface ClipboardNotificationState {
    data object Stopped : ClipboardNotificationState
    data object Running : ClipboardNotificationState
    data class Disabled(val reason: ClipboardNotificationDisabledReason) : ClipboardNotificationState
}

class ClipboardNotificationStatusTracker {
    private val _state = MutableStateFlow<ClipboardNotificationState>(ClipboardNotificationState.Stopped)
    val state: StateFlow<ClipboardNotificationState> = _state.asStateFlow()

    fun markRunning() {
        _state.value = ClipboardNotificationState.Running
    }

    fun markStopped() {
        _state.value = ClipboardNotificationState.Stopped
    }

    fun markDisabled(reason: ClipboardNotificationDisabledReason) {
        _state.value = ClipboardNotificationState.Disabled(reason)
    }
}

/** Process-wide notification-bar status observed by Settings. */
object ClipboardNotificationStatus {
    private val tracker = ClipboardNotificationStatusTracker()
    val state: StateFlow<ClipboardNotificationState> get() = tracker.state

    fun markRunning() = tracker.markRunning()
    fun markStopped() = tracker.markStopped()
    fun markDisabled(reason: ClipboardNotificationDisabledReason) = tracker.markDisabled(reason)
}
