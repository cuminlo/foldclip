package com.foldclip.app.core

import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.foldclip_ffi.ClipKind
import uniffi.foldclip_ffi.CoreEvent
import uniffi.foldclip_ffi.CoreException

class CoreEventFormatterTest {
    @Test
    fun describesAllEventTypes() {
        assertTrue(
            CoreEventFormatter.describe(
                CoreEvent.HistoryChanged(added = 1u, updated = 2u, removed = 3u),
            ).contains("History"),
        )
        assertTrue(
            CoreEventFormatter.describe(
                CoreEvent.PinnedChanged(added = 1u, updated = 0u, removed = 0u),
            ).contains("Pinned"),
        )
        assertTrue(
            CoreEventFormatter.describe(
                CoreEvent.SnippetsChanged(added = 2u, updated = 1u, removed = 0u),
            ).contains("Snippets"),
        )
        assertTrue(
            CoreEventFormatter.describe(
                CoreEvent.ConflictDetected("history/a.json", "duplicate"),
            ).contains("history/a.json"),
        )
        assertTrue(
            CoreEventFormatter.describe(
                CoreEvent.ConfigWarning("theme", "unknown value"),
            ).contains("theme"),
        )
        assertTrue(
            CoreEventFormatter.describe(
                CoreEvent.SyncAutoCopyCandidate("history/a.txt", 42L, ClipKind.TEXT),
            ).contains("history/a.txt"),
        )
    }

    @Test
    fun mapsTypedCoreErrorsToActionableChineseMessages() {
        assertTrue(CoreFailureFormatter.describe(CoreException.Io("permission denied")).contains("permission denied"))
        assertTrue(CoreFailureFormatter.describe(CoreException.InvalidPath("bad")).contains("bad"))
        assertTrue(
            CoreFailureFormatter.describe(CoreException.InvalidConfig("bad config"))
                .contains("bad config"),
        )
        assertTrue(
            CoreFailureFormatter.describe(CoreException.InvalidImage("bad image"))
                .contains("bad image"),
        )
        assertTrue(
            CoreFailureFormatter.describe(
                CoreException.PayloadTooLarge(ClipKind.TEXT, 100uL, 50uL),
            ).contains("100"),
        )
        assertTrue(
            CoreFailureFormatter.describe(CoreException.InvalidTimestamp(42L))
                .contains("42"),
        )
        assertTrue(CoreFailureFormatter.describe(CoreException.NotFound("missing")).contains("missing"))
        assertTrue(
            CoreFailureFormatter.describe(CoreException.AlreadyExists("exists"))
                .contains("exists"),
        )
        assertTrue(CoreFailureFormatter.describe(CoreException.InvalidInput("input")).contains("input"))
        assertTrue(
            CoreFailureFormatter.describe(CoreException.InvalidUtf8("a.md", "invalid"))
                .contains("a.md"),
        )
        assertTrue(
            CoreFailureFormatter.describe(
                CoreException.WriteVerificationFailed("a.md", "expected", "actual"),
            ).contains("a.md"),
        )
        assertTrue(
            CoreFailureFormatter.describe(CoreException.LocalCache("cache failure"))
                .contains("cache failure"),
        )
        assertTrue(
            CoreFailureFormatter.describe(CoreException.Serialization("serialize failure"))
                .contains("serialize failure"),
        )
    }

    @Test
    fun fallsBackForUnknownFailures() {
        assertTrue(CoreFailureFormatter.describe(RuntimeException("boom")).contains("boom"))
        assertTrue(CoreFailureFormatter.describe(IllegalStateException()).isNotBlank())
    }
}
