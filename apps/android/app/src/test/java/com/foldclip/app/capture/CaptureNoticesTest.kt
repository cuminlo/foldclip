package com.foldclip.app.capture

import com.foldclip.app.R
import com.foldclip.app.platform.ClipboardCaptureOutcome
import com.foldclip.app.platform.ClipboardContent
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class CaptureNoticesTest {
    @Test
    fun `sensitive clipboard content is ignored silently`() {
        assertNull(captureContentNoticeRes(ClipboardContent.Sensitive))
        assertNull(captureOutcomeMessageRes(ClipboardCaptureOutcome.Sensitive))
    }

    @Test
    fun `non-sensitive capture content maps to user notices`() {
        assertEquals(R.string.capture_empty, captureContentNoticeRes(ClipboardContent.Empty))
        assertEquals(R.string.capture_unsupported, captureContentNoticeRes(ClipboardContent.Unsupported))
        assertEquals(R.string.capture_read_failed, captureContentNoticeRes(ClipboardContent.Failed("io")))
        assertNull(captureContentNoticeRes(ClipboardContent.Text("hello")))
    }

    @Test
    fun `capture outcomes distinguish written content and limits`() {
        assertEquals(R.string.capture_saved_text, captureOutcomeMessageRes(ClipboardCaptureOutcome.Written("a", image = false)))
        assertEquals(R.string.capture_saved_image, captureOutcomeMessageRes(ClipboardCaptureOutcome.Written("b", image = true)))
        assertEquals(R.string.capture_self_write, captureOutcomeMessageRes(ClipboardCaptureOutcome.SelfWrite))
        assertEquals(R.string.capture_duplicate, captureOutcomeMessageRes(ClipboardCaptureOutcome.Duplicate))
        assertEquals(
            R.string.capture_text_too_large,
            captureOutcomeMessageRes(ClipboardCaptureOutcome.TooLarge(image = false, maxBytes = 1024)),
        )
        assertEquals(
            R.string.capture_image_too_large,
            captureOutcomeMessageRes(ClipboardCaptureOutcome.TooLarge(image = true, maxBytes = 1024)),
        )
    }
}
