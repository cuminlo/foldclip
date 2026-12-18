package com.foldclip.app.overlay

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class OverlayBubbleBehaviorTest {
    @Test
    fun snapsToLeftOrRightHalfOfScreen() {
        assertEquals(BubbleEdge.Left, OverlayBubbleBehavior.edgeFor(539.9f, 1080))
        assertEquals(BubbleEdge.Right, OverlayBubbleBehavior.edgeFor(540f, 1080))
        assertEquals(BubbleEdge.Right, OverlayBubbleBehavior.edgeFor(1079f, 1080))
    }

    @Test
    fun restingPositionKeepsMarginOnChosenEdge() {
        assertEquals(36, OverlayBubbleBehavior.restingX(BubbleEdge.Left, 150, 1080, 36))
        assertEquals(894, OverlayBubbleBehavior.restingX(BubbleEdge.Right, 150, 1080, 36))
    }

    @Test
    fun restingPositionDoesNotInvertOnNarrowScreens() {
        assertEquals(12, OverlayBubbleBehavior.restingX(BubbleEdge.Left, 150, 160, 12))
        assertEquals(12, OverlayBubbleBehavior.restingX(BubbleEdge.Right, 150, 160, 12))
    }

    @Test
    fun clampsDragWithinScreenAndVerticalMargin() {
        assertEquals(
            OverlayBubbleBehavior.Position(0, 24),
            OverlayBubbleBehavior.clamp(-40, 0, 150, 1080, 1920, 24),
        )
        assertEquals(
            OverlayBubbleBehavior.Position(930, 1746),
            OverlayBubbleBehavior.clamp(2000, 5000, 150, 1080, 1920, 24),
        )
    }

    @Test
    fun idleFadesAfterDelay() {
        assertFalse(OverlayBubbleBehavior.isIdle(2_999))
        assertTrue(OverlayBubbleBehavior.isIdle(3_000))
        assertEquals(1f, OverlayBubbleBehavior.targetAlpha(idle = false))
        assertEquals(0.55f, OverlayBubbleBehavior.targetAlpha(idle = true))
    }
}
