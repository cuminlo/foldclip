package com.foldclip.app.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test

class SnippetsStateTest {
    private val work = TestFixtures.group("work", order = 0)
    private val uncategorized = TestFixtures.group(Reordering.UNCATEGORIZED_GROUP_ID, order = Int.MAX_VALUE)
    private val a = TestFixtures.snippet("a", groupId = "work", title = "Alpha", body = "first body")
    private val b = TestFixtures.snippet("b", groupId = "work", title = "beta", body = "second BODY")
    private val c = TestFixtures.snippet("c", groupId = Reordering.UNCATEGORIZED_GROUP_ID, title = "loose", body = "x")
    private val state = SnippetsUiState(groups = listOf(work, uncategorized), snippets = listOf(a, b, c))

    @Test
    fun `rows follow group order and show every snippet when not searching`() {
        assertEquals(
            listOf(
                SnippetRow.Group(work, collapsed = false, count = 2),
                SnippetRow.Item(a, hasConflict = false, groupId = "work", position = 0, groupSize = 2),
                SnippetRow.Item(b, hasConflict = false, groupId = "work", position = 1, groupSize = 2),
                SnippetRow.Group(uncategorized, collapsed = false, count = 1),
                SnippetRow.Item(c, hasConflict = false, groupId = Reordering.UNCATEGORIZED_GROUP_ID, position = 0, groupSize = 1),
            ),
            state.rows(),
        )
    }

    @Test
    fun `search results do not expose positions so move actions stay disabled`() {
        val rows = state.copy(query = "BODY").rows()
        assertEquals(SnippetRow.Item(b, hasConflict = false, groupId = "work", position = -1, groupSize = 1), rows[1])
    }

    @Test
    fun `search filters by title and body case-insensitively and keeps groups open`() {
        val rows = state.copy(query = "BODY", collapsedGroups = setOf("work")).rows()
        assertEquals(listOf(SnippetRow.Group(work, collapsed = false, count = 1), SnippetRow.Item(b, hasConflict = false, groupId = "work", position = -1, groupSize = 1)), rows)
    }

    @Test
    fun `collapsed groups hide their snippets`() {
        assertEquals(
            listOf(
                SnippetRow.Group(work, collapsed = true, count = 2),
                SnippetRow.Group(uncategorized, collapsed = false, count = 1),
                SnippetRow.Item(c, hasConflict = false, groupId = Reordering.UNCATEGORIZED_GROUP_ID, position = 0, groupSize = 1),
            ),
            state.copy(collapsedGroups = setOf("work")).rows(),
        )
    }

    @Test
    fun `search without matches shows a message`() {
        assertEquals(listOf(SnippetRow.Message("没有匹配的片段")), state.copy(query = "nothing").rows())
    }

    @Test
    fun `conflict count merges flagged snippets and reported paths`() {
        val flagged = TestFixtures.snippet("k", groupId = "work", hasConflict = true)
        val updated = state.copy(snippets = listOf(a, flagged), conflictPaths = setOf(flagged.summary.relativePath, "snippets/other.md"))
        assertEquals(2, updated.conflictCount)
    }

    @Test
    fun `items carry the conflict flag from the catalog or from events`() {
        val rows = state.copy(conflictPaths = setOf(a.summary.relativePath)).rows()
        assertEquals(SnippetRow.Item(a, hasConflict = true, groupId = "work", position = 0, groupSize = 2), rows[1])
    }

    @Test
    fun `withCatalog prunes collapsed groups that were deleted`() {
        val updated = state.copy(collapsedGroups = setOf("gone", "work"), loading = true).withCatalog(listOf(work), listOf(a))
        assertEquals(setOf("work"), updated.collapsedGroups)
        assertFalse(updated.loading)
    }
}
