package com.foldclip.app.overlay

import org.junit.Assert.assertEquals
import org.junit.Test

class OverlayBubbleStatusTrackerTest {
    @Test
    fun tracksRunningDisabledAndStoppedTransitions() {
        val tracker = OverlayBubbleStatusTracker()
        assertEquals(OverlayBubbleState.Stopped, tracker.state.value)

        tracker.markRunning()
        assertEquals(OverlayBubbleState.Running, tracker.state.value)

        tracker.markDisabled(OverlayDisabledReason.PermissionRevoked)
        assertEquals(
            OverlayBubbleState.Disabled(OverlayDisabledReason.PermissionRevoked),
            tracker.state.value,
        )

        tracker.markStopped()
        assertEquals(OverlayBubbleState.Stopped, tracker.state.value)
    }
}
