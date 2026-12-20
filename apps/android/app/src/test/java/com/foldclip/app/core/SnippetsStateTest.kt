package com.foldclip.app.core

import com.foldclip.app.R
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SnippetsStateTest {
    private val work = TestFixtures.group("work", order = 0)
    private val uncategorized = TestFixtures.group(UNCATEGORIZED_GROUP_ID, order = Int.MAX_VALUE)
    private val a = TestFixtures.snippetSummary("a", groupId = "work", title = "Alpha")
    private val b = TestFixtures.snippetSummary("b", groupId = "work", title = "beta")
    private val c = TestFixtures.snippetSummary("c", groupId = UNCATEGORIZED_GROUP_ID, title = "loose")
    private val state = SnippetsUiState(groups = listOf(work, uncategorized), snippets = listOf(a, b, c))

    @Test
    fun `rows follow group order and show every snippet when not searching`() {
        assertEquals(
            listOf(
                SnippetRow.Group(work, collapsed = false, count = 2, position = 0, groupCount = 2),
                SnippetRow.Item(a, hasConflict = false, groupId = "work", position = 0, groupSize = 2),
                SnippetRow.Item(b, hasConflict = false, groupId = "work", position = 1, groupSize = 2),
                SnippetRow.Group(uncategorized, collapsed = false, count = 1, position = 1, groupCount = 2),
                SnippetRow.Item(c, hasConflict = false, groupId = UNCATEGORIZED_GROUP_ID, position = 0, groupSize = 1),
            ),
            state.rows(),
        )
    }

    @Test
    fun `search results do not expose positions so move actions stay disabled`() {
        val rows = state.copy(query = "BODY", searchResults = listOf(b)).rows()
        assertEquals(SnippetRow.Item(b, hasConflict = false, groupId = "work", position = -1, groupSize = 1), rows[1])
    }

    @Test
    fun `search rows come from core results and keep matched groups open`() {
        val rows = state.copy(query = "BODY", searchResults = listOf(b), collapsedGroups = setOf("work")).rows()
        assertEquals(
            listOf(
                SnippetRow.Group(work, collapsed = false, count = 1),
                SnippetRow.Item(b, hasConflict = false, groupId = "work", position = -1, groupSize = 1),
            ),
            rows,
        )
    }

    @Test
    fun `search does not filter client-side before core results arrive`() {
        assertTrue(state.copy(query = "Alpha").rows().isEmpty())
        assertEquals(listOf(SnippetRow.Empty(R.string.snippets_search_empty)), state.copy(query = "Alpha", searchResults = emptyList()).rows())
    }

    @Test
    fun `stale search results for another query are ignored`() {
        val updated = state.copy(query = "new").withSearchResults("old", listOf(b))
        assertEquals("new", updated.query)
        assertEquals(null, updated.searchResults)
    }

    @Test
    fun `collapsed groups hide their snippets`() {
        assertEquals(
            listOf(
                SnippetRow.Group(work, collapsed = true, count = 2, position = 0, groupCount = 2),
                SnippetRow.Group(uncategorized, collapsed = false, count = 1, position = 1, groupCount = 2),
                SnippetRow.Item(c, hasConflict = false, groupId = UNCATEGORIZED_GROUP_ID, position = 0, groupSize = 1),
            ),
            state.copy(collapsedGroups = setOf("work")).rows(),
        )
    }

    @Test
    fun `search without matches shows the empty placeholder`() {
        assertEquals(listOf(SnippetRow.Empty(R.string.snippets_search_empty)), state.copy(query = "nothing", searchResults = emptyList()).rows())
    }

    @Test
    fun `empty catalog yields no rows so the tab shows loading or its empty state`() {
        assertTrue(SnippetsUiState(loading = true).rows().isEmpty())
        assertTrue(SnippetsUiState().rows().isEmpty())
    }

    @Test
    fun `conflict count merges flagged snippets and reported paths`() {
        val flagged = TestFixtures.snippetSummary("k", groupId = "work", hasConflict = true)
        val updated = state.copy(snippets = listOf(a, flagged), conflictPaths = setOf(flagged.relativePath, "snippets/other.md"))
        assertEquals(2, updated.conflictCount)
    }

    @Test
    fun `items carry the conflict flag from the catalog or from events`() {
        val rows = state.copy(conflictPaths = setOf(a.relativePath)).rows()
        assertEquals(SnippetRow.Item(a, hasConflict = true, groupId = "work", position = 0, groupSize = 2), rows[1])
    }

    @Test
    fun `disabled snippets and groups remain visible in the unfiltered catalog`() {
        val disabledGroup = TestFixtures.group("off", enabled = false)
        val disabled = TestFixtures.snippetSummary("d", groupId = "off", enabled = false)
        val rows = SnippetsUiState(groups = listOf(disabledGroup), snippets = listOf(disabled)).rows()
        assertEquals(
            listOf(
                SnippetRow.Group(disabledGroup, collapsed = false, count = 1, position = 0, groupCount = 1),
                SnippetRow.Item(disabled, hasConflict = false, groupId = "off", position = 0, groupSize = 1),
            ),
            rows,
        )
    }

    @Test
    fun `withCatalog prunes collapsed groups that were deleted`() {
        val updated = state.copy(collapsedGroups = setOf("gone", "work"), loading = true).withCatalog(listOf(work), listOf(a))
        assertEquals(setOf("work"), updated.collapsedGroups)
        assertFalse(updated.loading)
    }
}
