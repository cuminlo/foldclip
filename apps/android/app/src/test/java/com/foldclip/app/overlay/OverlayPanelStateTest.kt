package com.foldclip.app.overlay

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class OverlayPanelStateTest {
    private val loaded = OverlayPanelContent(
        listOf(
            OverlayPanelGroup(
                OverlayPanelSection.Snippets,
                listOf(OverlayPanelRow.Snippet(com.foldclip.app.core.TestFixtures.snippetSummary("s1"))),
            ),
        ),
    )

    @Test
    fun openingStartsLoadingBrowseResults() {
        val state = OverlayPanelState().opened()

        assertTrue(state.isOpen)
        assertTrue(state.loading)
        assertFalse(state.isSearching)
        assertNull(state.error)
    }

    @Test
    fun changingQueryClearsStaleResultsAndMarksLoading() {
        val opened = OverlayPanelState().opened().withContent("", loaded)
        val searching = opened.withQuery("签名")

        assertTrue(searching.isSearching)
        assertEquals("签名", searching.query)
        assertTrue(searching.loading)
        assertTrue(searching.content.isEmpty)
    }

    @Test
    fun sameQueryDoesNotResetCurrentState() {
        val searching = OverlayPanelState().opened().withQuery("abc").withContent("abc", loaded)
        assertEquals(searching, searching.withQuery("abc"))
    }

    @Test
    fun ignoresResultsForAnOlderQuery() {
        val searching = OverlayPanelState().opened().withQuery("n").withQuery("new")

        val staleContent = searching.withContent("n", loaded)
        val staleError = searching.withError("n", "旧错误")

        assertEquals(searching, staleContent)
        assertEquals(searching, staleError)

        val current = searching.withContent("new", loaded)
        assertEquals(loaded, current.content)
        assertFalse(current.loading)
        assertNull(current.error)

        val failed = searching.withError("new", "失败")
        assertTrue(failed.content.isEmpty)
        assertFalse(failed.loading)
        assertEquals("失败", failed.error)
    }

    @Test
    fun closedPanelDropsLateResults() {
        val closed = OverlayPanelState().opened().closed()

        assertFalse(closed.isOpen)
        assertEquals(closed, closed.withContent("", loaded))
        assertEquals(closed, closed.withQuery("late"))
    }
}
