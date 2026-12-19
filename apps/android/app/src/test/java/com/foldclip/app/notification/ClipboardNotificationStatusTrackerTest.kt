package com.foldclip.app.notification

import org.junit.Assert.assertEquals
import org.junit.Test

class ClipboardNotificationStatusTrackerTest {
    @Test
    fun tracksRunningDisabledAndStoppedTransitions() {
        val tracker = ClipboardNotificationStatusTracker()
        assertEquals(ClipboardNotificationState.Stopped, tracker.state.value)

        tracker.markRunning()
        assertEquals(ClipboardNotificationState.Running, tracker.state.value)

        tracker.markDisabled(ClipboardNotificationDisabledReason.NotificationPermissionMissing)
        assertEquals(
            ClipboardNotificationState.Disabled(ClipboardNotificationDisabledReason.NotificationPermissionMissing),
            tracker.state.value,
        )

        tracker.markStopped()
        assertEquals(ClipboardNotificationState.Stopped, tracker.state.value)
    }
}
