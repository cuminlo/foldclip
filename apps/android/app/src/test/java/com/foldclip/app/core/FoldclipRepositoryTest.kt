@file:OptIn(kotlinx.coroutines.ExperimentalCoroutinesApi::class)

package com.foldclip.app.core

import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestDispatcher
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.foldclip_ffi.OrderUpdate
import uniffi.foldclip_ffi.PromoteClipOutcome
import uniffi.foldclip_ffi.PromoteSkipReason
import uniffi.foldclip_ffi.SnippetGroupMove
import uniffi.foldclip_ffi.SnippetMove

class FoldclipRepositoryTest {
    private class Harness(dispatcher: TestDispatcher) {
        val session = FakeCoreSession()
        val runner = CoreEngineRunner(
            eventDispatcher = CoreEventDispatcher(),
            opener = CoreSessionOpener { _, _, _ -> session },
            versionReader = { "0.2.1" },
            ioDispatcher = dispatcher,
        )
        val repository = FoldclipRepository(runner) { "PENDING" }
    }

    @Test
    fun textForCopyPromotesOnlyWhenMoveToTopIsOn() = runTest {
        val h = Harness(StandardTestDispatcher(testScheduler))
        h.runner.open("/sync", "/cache")
        h.session.textByPath["new.md"] = "body"
        h.session.promoteOutcome = { PromoteClipOutcome.Promoted(TestFixtures.movedClip(it, "new.md")) }

        val copied = h.repository.textForCopy("old.md", moveToTopOnPaste = true)
        assertEquals(TextForCopy("body", "new.md"), (copied as CoreResult.Ok<TextForCopy>).value)
        assertEquals(listOf("promote:old.md", "loadText:new.md"), h.session.calls)
    }

    @Test
    fun textForCopyWithoutPromotionReadsTheOriginalPath() = runTest {
        val h = Harness(StandardTestDispatcher(testScheduler))
        h.runner.open("/sync", "/cache")
        h.session.textByPath["old.md"] = "body"

        val copied = h.repository.textForCopy("old.md", moveToTopOnPaste = false)
        assertEquals(TextForCopy("body", "old.md"), (copied as CoreResult.Ok<TextForCopy>).value)
        assertEquals(listOf("loadText:old.md"), h.session.calls)
    }

    @Test
    fun skippedPromotionKeepsTheOriginalPath() = runTest {
        val h = Harness(StandardTestDispatcher(testScheduler))
        h.runner.open("/sync", "/cache")
        h.session.textByPath["pinned/a.md"] = "body"
        h.session.promoteOutcome = { PromoteClipOutcome.Skipped(it, PromoteSkipReason.PINNED) }

        val copied = h.repository.textForCopy("pinned/a.md", moveToTopOnPaste = true)
        assertEquals("pinned/a.md", (copied as CoreResult.Ok<TextForCopy>).value.relativePath)
        assertEquals("body", (copied as CoreResult.Ok<TextForCopy>).value.text)
    }

    @Test
    fun imageForCopyLoadsBytesFromThePromotedPath() = runTest {
        val h = Harness(StandardTestDispatcher(testScheduler))
        h.runner.open("/sync", "/cache")
        h.session.promoteOutcome = { PromoteClipOutcome.Skipped(it, PromoteSkipReason.PINNED) }

        val image = h.repository.imageForCopy("pinned/a.png", moveToTopOnPaste = true)
        assertTrue(image is CoreResult.Failed)
        assertEquals(listOf("promote:pinned/a.png"), h.session.calls)
    }

    @Test
    fun loadSnippetTextReadsSnippetBodyThroughReadSnippet() = runTest {
        val h = Harness(StandardTestDispatcher(testScheduler))
        h.runner.open("/sync", "/cache")
        h.session.snippetsByPath["snippets/a.md"] = TestFixtures.snippet("a", body = "snippet body")

        val result = h.repository.loadSnippetText("snippets/a.md")
        assertEquals("snippet body", (result as CoreResult.Ok<String>).value)
        assertEquals(listOf("readSnippet:snippets/a.md"), h.session.calls)
    }

    @Test
    fun saveTextAsSnippetFallsBackToThePlaceholderTitle() = runTest {
        val h = Harness(StandardTestDispatcher(testScheduler))
        h.runner.open("/sync", "/cache")
        h.session.textByPath["a.md"] = "body"

        h.repository.saveTextAsSnippet("a.md", "work", "  ")
        h.repository.saveTextAsSnippet("a.md", "work", "Named")

        assertEquals(listOf("PENDING", "Named"), h.session.createSnippetRequests.map { it.title })
        assertEquals(listOf("work", "work"), h.session.createSnippetRequests.map { it.groupId })
        assertEquals("body", h.session.createSnippetRequests[0].body)
    }

    @Test
    fun moveSnippetSendsOnlyTheCoreMoveIntent() = runTest {
        val h = Harness(StandardTestDispatcher(testScheduler))
        h.runner.open("/sync", "/cache")

        val result = h.repository.moveSnippet("work", "snippets/b.md", fromIndex = 1u, toIndex = 0u)
        assertTrue(result is CoreResult.Ok)
        assertEquals(listOf(SnippetMove("work", "snippets/b.md", 1u, 0u)), h.session.snippetMoves)
        assertTrue(h.session.updateSnippetRequests.isEmpty())
    }

    @Test
    fun togglingASnippetLeavesOrderAndOtherFieldsUntouched() = runTest {
        val h = Harness(StandardTestDispatcher(testScheduler))
        h.runner.open("/sync", "/cache")

        h.repository.updateSnippet("snippets/a.md", title = null, body = null, enabled = false)

        val request = h.session.updateSnippetRequests.single().second
        assertEquals(OrderUpdate.Keep, request.order)
        assertEquals(false, request.enabled)
        assertNull(request.title)
        assertNull(request.body)
    }

    @Test
    fun groupMoveIsDelegatedAndToggleAndRenamePreserveOrder() = runTest {
        val h = Harness(StandardTestDispatcher(testScheduler))
        h.runner.open("/sync", "/cache")

        h.repository.moveSnippetGroup("work", fromIndex = 1u, toIndex = 0u)
        h.repository.setSnippetGroupEnabled("work", enabled = false)
        h.repository.renameSnippetGroup("work", "Client")

        assertEquals(listOf(SnippetGroupMove("work", 1u, 0u)), h.session.groupMoves)
        assertEquals(listOf(OrderUpdate.Keep, OrderUpdate.Keep), h.session.updateGroupRequests.map { it.second.order })
        assertEquals(listOf(false, null), h.session.updateGroupRequests.map { it.second.enabled })
        assertEquals(listOf(null, "Client"), h.session.updateGroupRequests.map { it.second.name })
    }
}
