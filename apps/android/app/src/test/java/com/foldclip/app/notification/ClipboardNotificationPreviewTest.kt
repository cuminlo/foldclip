package com.foldclip.app.notification

import com.foldclip.app.core.TestFixtures
import com.foldclip.app.platform.ClipCopy
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import uniffi.foldclip_ffi.ClipKind
import uniffi.foldclip_ffi.ClipZone

class ClipboardNotificationPreviewTest {
    @Test
    fun prefersNewestVisibleHistoryClip() {
        val overview = TestFixtures.overview(
            pinned = listOf(TestFixtures.clip("pinned", zone = ClipZone.PINNED, preview = "pinned text")),
            visible = listOf(TestFixtures.clip("newest", preview = "newest text"), TestFixtures.clip("older")),
        )
        assertEquals("newest text", ClipboardNotificationPreview.of(ClipCopy.latestClip(overview), "image"))
    }

    @Test
    fun fallsBackToNewestPinnedClipWhenHistoryIsEmpty() {
        val overview = TestFixtures.overview(
            pinned = listOf(TestFixtures.clip("pinned", zone = ClipZone.PINNED, preview = "pinned text")),
        )
        assertEquals("pinned text", ClipboardNotificationPreview.of(ClipCopy.latestClip(overview), "image"))
    }

    @Test
    fun collapsesLineBreaksAndTruncatesLongText() {
        val long = "line one\nline two\r\n" + "x".repeat(200)
        val preview = ClipboardNotificationPreview.of(TestFixtures.clip("long", preview = long), "image")
        assertEquals("line one line two " + "x".repeat(102), preview)
    }

    @Test
    fun imageClipUsesLabelAndEmptyHistoryGivesNull() {
        assertEquals(
            "image",
            ClipboardNotificationPreview.of(TestFixtures.clip("img", kind = ClipKind.IMAGE, preview = ""), "image"),
        )
        assertNull(ClipboardNotificationPreview.of(ClipCopy.latestClip(TestFixtures.overview()), "image"))
    }
}
