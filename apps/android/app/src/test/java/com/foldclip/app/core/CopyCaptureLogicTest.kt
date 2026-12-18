package com.foldclip.app.core

import java.io.ByteArrayInputStream
import java.io.IOException
import java.io.InputStream
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class CopyCaptureLogicTest {
    @Test
    fun `self write fingerprints expire after ttl and accept images`() {
        var now = 0L
        val window = SelfWriteFingerprintWindow(ttlMs = 1_000L, nowMs = { now })
        val textFp = ClipboardFingerprint.text("hello")
        val imageFp = ClipboardFingerprint.image(byteArrayOf(1, 2, 3))
        val uriFp = ClipboardFingerprint.imageUri("content://media/images/1")

        window.record(textFp, imageFp, uriFp)
        assertTrue(window.contains(textFp))
        assertTrue(window.contains(imageFp))
        assertTrue(window.contains(uriFp))

        now = 1_000L
        assertTrue(window.contains(textFp))
        now = 1_001L
        assertFalse(window.contains(textFp))
        assertFalse(window.contains(imageFp))
    }

    @Test
    fun `guard skips self writes, suppresses immediate duplicates, and recovers after windows`() {
        var now = 0L
        val selfWrites = SelfWriteFingerprintWindow(ttlMs = 1_000L, nowMs = { now })
        val guard = ClipboardCaptureGuard(selfWrites = selfWrites, handledTtlMs = 2_000L, nowMs = { now })

        guard.recordSelfWrite("fp")
        assertEquals(CaptureClaim.SELF_WRITE, guard.claim("fp"))

        now = 1_001L
        assertEquals(CaptureClaim.NEW, guard.claim("fp"))
        assertEquals(CaptureClaim.DUPLICATE, guard.claim("fp"))
        guard.release("fp")
        assertEquals(CaptureClaim.NEW, guard.claim("fp"))

        now = 3_002L
        assertEquals(CaptureClaim.NEW, guard.claim("fp"))
    }

    @Test
    fun `policy drops sensitive clipboard on api 33 only`() {
        val sensitive = ClipboardSnapshot(
            sensitiveFlag = true,
            items = listOf(ClipboardItem(text = "secret")),
        )
        assertEquals(ClipboardSelection.Sensitive, ClipboardCapturePolicy.select(sensitive, 33))
        assertEquals(ClipboardSelection.Text("secret"), ClipboardCapturePolicy.select(sensitive, 32))
    }

    @Test
    fun `policy chooses text and valid image content uris`() {
        val text = ClipboardSnapshot(
            sensitiveFlag = false,
            items = listOf(
                ClipboardItem(text = "  "),
                ClipboardItem(uri = "content://media/images/1", mimeType = "image/png"),
                ClipboardItem(text = "hello"),
            ),
        )
        assertEquals(ClipboardSelection.Text("hello"), ClipboardCapturePolicy.select(text, 34))

        val image = ClipboardSnapshot(
            sensitiveFlag = false,
            items = listOf(ClipboardItem(uri = "content://media/images/1", mimeType = "image/png")),
        )
        assertEquals(
            ClipboardSelection.Image("content://media/images/1", "image/png"),
            ClipboardCapturePolicy.select(image, 34),
        )

        val badUri = ClipboardSnapshot(items = listOf(ClipboardItem(uri = "https://example.com/a.png")))
        assertEquals(ClipboardSelection.Unsupported, ClipboardCapturePolicy.select(badUri, 34))

        val nonImage = ClipboardSnapshot(
            items = listOf(ClipboardItem(uri = "content://docs/1", mimeType = "application/pdf")),
        )
        assertEquals(ClipboardSelection.Empty, ClipboardCapturePolicy.select(nonImage, 34))
    }

    @Test
    fun `content uri policy accepts only clean content uris`() {
        assertTrue(ContentUriPolicy.isSupported("content://media/images/1"))
        assertTrue(ContentUriPolicy.isSupported("content://media/images/1?w=100"))
        assertFalse(ContentUriPolicy.isSupported(null))
        assertFalse(ContentUriPolicy.isSupported(""))
        assertFalse(ContentUriPolicy.isSupported("file:///tmp/a.png"))
        assertFalse(ContentUriPolicy.isSupported("content:///missing-authority"))
        assertFalse(ContentUriPolicy.isSupported("content://media/with space"))
        assertFalse(ContentUriPolicy.isSupported("content://:bad/a"))
        assertFalse(ContentUriPolicy.isSupported(" content://media/a"))
    }

    @Test
    fun `limits and bounded read enforce caps without buffering past limit`() {
        assertEquals(10L * 1024L * 1024L, ClipboardLimits.bytesForMegabytes(10u))
        assertEquals(6L, ClipboardLimits.utf8Length("你好"))
        assertTrue(ClipboardLimits.fitsText("你好", 6L))
        assertFalse(ClipboardLimits.fitsText("你好", 5L))

        val ok = BoundedRead.read(ByteArrayInputStream(byteArrayOf(1, 2, 3)), maxBytes = 3L)
        assertTrue(ok is BoundedReadResult.Ok)
        assertArrayEquals(byteArrayOf(1, 2, 3), (ok as BoundedReadResult.Ok).bytes)

        val tooLarge = BoundedRead.read(ByteArrayInputStream(ByteArray(4)), maxBytes = 3L)
        assertTrue(tooLarge is BoundedReadResult.TooLarge)
        assertEquals(3L, (tooLarge as BoundedReadResult.TooLarge).maxBytes)

        val failed = BoundedRead.read(
            object : InputStream() {
                override fun read(): Int = throw IOException("boom")
                override fun read(b: ByteArray, off: Int, len: Int): Int = throw IOException("boom")
            },
            maxBytes = 10L,
        )
        assertTrue(failed is BoundedReadResult.Failed)
    }

    @Test
    fun `share payload parser accepts text, single image, and multi images`() {
        assertEquals(
            SharedPayload.Text("hello"),
            SharePayloadParser.parse(
                action = SharePayloadParser.ACTION_SEND,
                mimeType = "text/plain; charset=utf-8",
                text = "hello",
                singleUri = null,
            ),
        )

        assertEquals(
            SharedPayload.Images(listOf(SharedImage("content://media/1", "image/jpeg"))),
            SharePayloadParser.parse(
                action = SharePayloadParser.ACTION_SEND,
                mimeType = "image/jpeg",
                text = null,
                singleUri = "content://media/1",
            ),
        )

        assertEquals(
            SharedPayload.Images(
                listOf(
                    SharedImage("content://media/1", null),
                    SharedImage("content://media/2", null),
                ),
            ),
            SharePayloadParser.parse(
                action = SharePayloadParser.ACTION_SEND_MULTIPLE,
                mimeType = "image/*",
                text = null,
                singleUri = null,
                multiUris = listOf("content://media/1", "content://media/2", "content://media/1"),
            ),
        )
    }

    @Test
    fun `share payload parser reports unsupported and invalid payloads`() {
        assertEquals(
            SharedPayload.Unsupported(ShareUnsupportedReason.NO_TEXT),
            SharePayloadParser.parse(
                action = SharePayloadParser.ACTION_SEND,
                mimeType = "text/plain",
                text = "   ",
                singleUri = null,
            ),
        )
        assertEquals(
            SharedPayload.Unsupported(ShareUnsupportedReason.NO_IMAGE),
            SharePayloadParser.parse(
                action = SharePayloadParser.ACTION_SEND,
                mimeType = "image/png",
                text = null,
                singleUri = null,
            ),
        )
        assertEquals(
            SharedPayload.Unsupported(ShareUnsupportedReason.INVALID_URI),
            SharePayloadParser.parse(
                action = SharePayloadParser.ACTION_SEND,
                mimeType = "image/png",
                text = null,
                singleUri = "file:///tmp/a.png",
            ),
        )
        assertEquals(
            SharedPayload.Unsupported(ShareUnsupportedReason.UNSUPPORTED_TYPE),
            SharePayloadParser.parse(
                action = SharePayloadParser.ACTION_SEND,
                mimeType = "application/pdf",
                text = null,
                singleUri = "content://docs/1",
            ),
        )
        assertEquals(
            SharedPayload.Unsupported(ShareUnsupportedReason.UNSUPPORTED_ACTION),
            SharePayloadParser.parse(
                action = "android.intent.action.VIEW",
                mimeType = "text/plain",
                text = "hello",
                singleUri = null,
            ),
        )
    }
}
