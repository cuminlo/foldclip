package com.foldclip.app.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ShizukuClipboardTest {
    @Test
    fun `status resolves in prerequisite order and stays disabled by default`() {
        val disabled = ShizukuRuntimeState(
            installed = true,
            binderRunning = true,
            permissionGranted = true,
        )
        assertEquals(ShizukuStatus.DISABLED, disabled.status)

        val enabled = ShizukuRuntimeState(enabled = true)
        assertEquals(ShizukuStatus.NOT_INSTALLED, enabled.status)
        assertEquals(
            ShizukuStatus.SERVICE_NOT_RUNNING,
            enabled.copy(installed = true).status,
        )
        assertEquals(
            ShizukuStatus.PERMISSION_NOT_GRANTED,
            enabled.copy(installed = true, binderRunning = true).status,
        )
        assertEquals(
            ShizukuStatus.READY,
            enabled.copy(
                installed = true,
                binderRunning = true,
                permissionGranted = true,
            ).status,
        )
        assertEquals(
            ShizukuStatus.API_DEGRADED,
            enabled.copy(
                installed = true,
                binderRunning = true,
                permissionGranted = true,
                degradedReason = "reflection failed",
            ).status,
        )
    }

    @Test
    fun `reducer enables listening only while ready and clears stale degradation on recovery`() {
        val ready = ShizukuRuntimeState(
            enabled = true,
            installed = true,
            binderRunning = true,
            permissionGranted = true,
        )

        val listening = ShizukuStateReducer.reduce(ready, ShizukuStateEvent.ListeningChanged(true))
        assertTrue(listening.listening)
        assertEquals(ShizukuStatus.READY, listening.status)

        val degraded = ShizukuStateReducer.reduce(
            listening,
            ShizukuStateEvent.Degraded("Shizuku 服务不可用"),
        )
        assertEquals(ShizukuStatus.API_DEGRADED, degraded.status)
        assertEquals("Shizuku 服务不可用", degraded.degradedReason)
        assertFalse(degraded.listening)

        val reenabled = ShizukuStateReducer.reduce(
            ShizukuStateReducer.reduce(degraded, ShizukuStateEvent.EnabledChanged(false)),
            ShizukuStateEvent.EnabledChanged(true),
        )
        assertEquals(ShizukuStatus.READY, reenabled.status)
        assertEquals(null, reenabled.degradedReason)
    }

    @Test
    fun `reducer treats binder return and permission grant as fresh attempts`() {
        val down = ShizukuRuntimeState(
            enabled = true,
            installed = true,
            binderRunning = false,
            degradedReason = "service died",
        )
        val running = ShizukuStateReducer.reduce(
            down,
            ShizukuStateEvent.BinderStateChanged(installed = true, binderRunning = true),
        )
        assertEquals(null, running.degradedReason)
        assertEquals(ShizukuStatus.PERMISSION_NOT_GRANTED, running.status)

        val denied = ShizukuStateReducer.reduce(
            running.copy(degradedReason = "stale error"),
            ShizukuStateEvent.PermissionChanged(false),
        )
        assertEquals(ShizukuStatus.PERMISSION_NOT_GRANTED, denied.status)
        assertEquals(null, denied.degradedReason)

        val granted = ShizukuStateReducer.reduce(
            denied.copy(degradedReason = "stale error"),
            ShizukuStateEvent.PermissionChanged(true),
        )
        assertEquals(ShizukuStatus.READY, granted.status)
        assertEquals(null, granted.degradedReason)
    }

    @Test
    fun `reducer never reports listening when prerequisites are missing`() {
        val missing = ShizukuRuntimeState(enabled = true, installed = true)
        val result = ShizukuStateReducer.reduce(missing, ShizukuStateEvent.ListeningChanged(true))
        assertFalse(result.listening)

        val ready = result.copy(binderRunning = true, permissionGranted = true)
        val lost = ShizukuStateReducer.reduce(
            ready.copy(listening = true),
            ShizukuStateEvent.BinderStateChanged(installed = true, binderRunning = false),
        )
        assertFalse(lost.listening)
        assertEquals(ShizukuStatus.SERVICE_NOT_RUNNING, lost.status)
    }

    @Test
    fun `blacklist normalizes validates deduplicates and serializes deterministically`() {
        assertEquals("com.example.app", ShizukuClipboardBlacklist.normalize("  Com.Example.APP "))
        assertEquals(null, ShizukuClipboardBlacklist.normalize(""))
        assertEquals(null, ShizukuClipboardBlacklist.normalize("singleword"))
        assertEquals(null, ShizukuClipboardBlacklist.normalize("com..bad"))
        assertEquals(null, ShizukuClipboardBlacklist.normalize("com.bad app"))
        assertEquals(null, ShizukuClipboardBlacklist.normalize("com.1bad"))

        val parsed = ShizukuClipboardBlacklist.parse(
            "COM.Example.App\n\ncom.example.app\ncom.other.tool\nnot a package\n",
        )
        assertEquals(setOf("com.example.app", "com.other.tool"), parsed)
        assertEquals(
            "com.example.app\ncom.other.tool",
            ShizukuClipboardBlacklist.serialize(listOf("com.other.tool", "com.example.app", "bad")),
        )
        assertTrue(ShizukuClipboardBlacklist.contains(parsed, "COM.EXAMPLE.APP"))
        assertFalse(ShizukuClipboardBlacklist.contains(parsed, "com.unknown.app"))
        assertFalse(ShizukuClipboardBlacklist.contains(parsed, null))
    }

    @Test
    fun `filter runs sensitive then self-write then blacklist before selecting payload`() {
        val blacklist = setOf("com.blacklisted.app")
        val sensitive = ShizukuClipboardEvent(
            sourcePackage = "com.blacklisted.app",
            sensitive = true,
            text = "hello",
        )
        assertEquals(
            ShizukuFilterDecision.SkipSensitive,
            ShizukuClipboardFilter.evaluate(sensitive, blacklist) { true },
        )

        val selfWrittenAndBlacklisted = ShizukuClipboardEvent(
            sourcePackage = "com.blacklisted.app",
            text = "hello",
        )
        assertEquals(
            ShizukuFilterDecision.SkipSelfWrite,
            ShizukuClipboardFilter.evaluate(selfWrittenAndBlacklisted, blacklist) { true },
        )

        val blacklisted = ShizukuClipboardEvent(
            sourcePackage = "COM.Blacklisted.App",
            text = "hello",
        )
        assertEquals(
            ShizukuFilterDecision.SkipBlacklisted,
            ShizukuClipboardFilter.evaluate(blacklisted, blacklist) { false },
        )
    }

    @Test
    fun `filter captures text and valid images only when not suppressed`() {
        val noBlacklist = emptySet<String>()

        assertEquals(
            ShizukuFilterDecision.CaptureText("  hello\nworld "),
            ShizukuClipboardFilter.evaluate(
                ShizukuClipboardEvent(sourcePackage = "com.chat.app", text = "  hello\nworld "),
                noBlacklist,
            ) { false },
        )

        assertEquals(
            ShizukuFilterDecision.CaptureImage("content://media/external/images/1", "image/png"),
            ShizukuClipboardFilter.evaluate(
                ShizukuClipboardEvent(
                    sourcePackage = "com.gallery.app",
                    imageUri = "content://media/external/images/1",
                    imageMimeType = " IMAGE/PNG ",
                ),
                noBlacklist,
            ) { false },
        )
    }

    @Test
    fun `filter drops sensitive empty unsupported and self-written images`() {
        val noBlacklist = emptySet<String>()
        val base = ShizukuClipboardEvent(sourcePackage = "com.gallery.app")
        val imageUri = "content://media/external/images/1"

        assertEquals(
            ShizukuFilterDecision.SkipSensitive,
            ShizukuClipboardFilter.evaluate(base.copy(sensitive = true), noBlacklist) { false },
        )
        assertEquals(
            ShizukuFilterDecision.SkipEmpty,
            ShizukuClipboardFilter.evaluate(base.copy(text = "   "), noBlacklist) { false },
        )
        assertEquals(
            ShizukuFilterDecision.SkipUnsupported,
            ShizukuClipboardFilter.evaluate(
                base.copy(imageUri = "file:///tmp/image.png", imageMimeType = "image/png"),
                noBlacklist,
            ) { false },
        )
        assertEquals(
            ShizukuFilterDecision.SkipUnsupported,
            ShizukuClipboardFilter.evaluate(
                base.copy(imageUri = imageUri, imageMimeType = "audio/mpeg"),
                noBlacklist,
            ) { false },
        )
        assertEquals(
            ShizukuFilterDecision.SkipSelfWrite,
            ShizukuClipboardFilter.evaluate(
                base.copy(imageUri = imageUri, imageMimeType = "image/png"),
                noBlacklist,
            ) { fingerprint ->
                fingerprint == ClipboardFingerprint.imageUri(imageUri)
            },
        )
    }

    @Test
    fun `filter applies blacklist even to empty or unsupported payloads`() {
        val blacklist = setOf("com.blocked.app")
        assertEquals(
            ShizukuFilterDecision.SkipBlacklisted,
            ShizukuClipboardFilter.evaluate(
                ShizukuClipboardEvent(sourcePackage = "com.blocked.app"),
                blacklist,
            ) { false },
        )
        assertEquals(
            ShizukuFilterDecision.SkipBlacklisted,
            ShizukuClipboardFilter.evaluate(
                ShizukuClipboardEvent(
                    sourcePackage = "com.blocked.app",
                    imageUri = "content://media/external/images/1",
                    imageMimeType = "text/plain",
                ),
                blacklist,
            ) { false },
        )
    }
}
