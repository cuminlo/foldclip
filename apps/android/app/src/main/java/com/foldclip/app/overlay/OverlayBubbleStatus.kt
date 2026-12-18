package com.foldclip.app.overlay

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

enum class OverlayDisabledReason {
    PermissionMissing,
    PermissionRevoked,
    WindowError,
    ServiceStartFailed,
}

sealed interface OverlayBubbleState {
    data object Stopped : OverlayBubbleState
    data object Running : OverlayBubbleState
    data class Disabled(val reason: OverlayDisabledReason) : OverlayBubbleState
}

class OverlayBubbleStatusTracker {
    private val _state = MutableStateFlow<OverlayBubbleState>(OverlayBubbleState.Stopped)
    val state: StateFlow<OverlayBubbleState> = _state.asStateFlow()

    fun markRunning() {
        _state.value = OverlayBubbleState.Running
    }

    fun markStopped() {
        _state.value = OverlayBubbleState.Stopped
    }

    fun markDisabled(reason: OverlayDisabledReason) {
        _state.value = OverlayBubbleState.Disabled(reason)
    }
}

/** Process-wide bubble status observed by Settings; the service reports failures here. */
object OverlayBubbleStatus {
    private val tracker = OverlayBubbleStatusTracker()
    val state: StateFlow<OverlayBubbleState> get() = tracker.state

    fun markRunning() = tracker.markRunning()
    fun markStopped() = tracker.markStopped()
    fun markDisabled(reason: OverlayDisabledReason) = tracker.markDisabled(reason)
}
