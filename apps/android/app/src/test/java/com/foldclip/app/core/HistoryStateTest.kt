package com.foldclip.app.core

import com.foldclip.app.R
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.foldclip_ffi.ClipZone
import uniffi.foldclip_ffi.FoldGroup
import uniffi.foldclip_ffi.HistoryOverview
import uniffi.foldclip_ffi.SearchResults

class HistoryStateTest {
    private val pinned = TestFixtures.clip("p1", zone = ClipZone.PINNED)
    private val recent = listOf(TestFixtures.clip("r1"), TestFixtures.clip("r2"))
    private val groups = listOf(FoldGroup(index = 0u, startRank = 3u, endRank = 12u, count = 10u), FoldGroup(index = 1u, startRank = 13u, endRank = 22u, count = 10u))
    private val overview = HistoryOverview(pinned = listOf(pinned), visibleHistory = recent, foldGroups = groups, totalHistoryCount = 22u)

    @Test
    fun `rows list pinned first, then visible history, then fold headers`() {
        val rows = HistoryUiState(overview = overview).rows()
        assertEquals(
            listOf(
                HistoryRow.Section(R.string.history_section_pinned, 1u),
                HistoryRow.Clip(pinned),
                HistoryRow.Section(R.string.history_section_recent, 2u),
                HistoryRow.Clip(recent[0]),
                HistoryRow.Clip(recent[1]),
                HistoryRow.Fold(groups[0], expanded = false, loading = false),
                HistoryRow.Fold(groups[1], expanded = false, loading = false),
            ),
            rows,
        )
    }

    @Test
    fun `expanded groups show their lazily loaded clips`() {
        val groupClip = TestFixtures.clip("g0")
        val rows = HistoryUiState(overview = overview, expandedGroups = setOf(0u), groupClips = mapOf(0u to listOf(groupClip))).rows()
        assertEquals(HistoryRow.Fold(groups[0], expanded = true, loading = false), rows[5])
        assertEquals(HistoryRow.Clip(groupClip), rows[6])
        assertEquals(HistoryRow.Fold(groups[1], expanded = false, loading = false), rows[7])
        assertEquals(8, rows.size)
    }

    @Test
    fun `toggleGroup expands and collapses`() {
        val state = HistoryUiState(overview = overview)
        assertEquals(setOf(1u), state.toggleGroup(1u).expandedGroups)
        assertTrue(state.toggleGroup(1u).toggleGroup(1u).expandedGroups.isEmpty())
    }

    @Test
    fun `withOverview drops groups that no longer exist`() {
        val state = HistoryUiState(
            overview = overview,
            loading = true,
            expandedGroups = setOf(0u, 1u),
            loadingGroups = setOf(1u),
            groupClips = mapOf(0u to listOf(TestFixtures.clip("g0"))),
        )
        val updated = state.withOverview(overview.copy(foldGroups = listOf(groups[1])))
        assertEquals(setOf(1u), updated.expandedGroups)
        assertEquals(setOf(1u), updated.loadingGroups)
        assertTrue(updated.groupClips.isEmpty())
        assertFalse(updated.loading)
    }

    @Test
    fun `search results replace the overview rows`() {
        val snippet = TestFixtures.snippetSummary("s1")
        val rows = HistoryUiState(
            query = "abc",
            searchResults = SearchResults(clips = listOf(recent[0]), snippets = listOf(snippet)),
        ).rows()
        assertEquals(
            listOf(HistoryRow.Section(R.string.tab_history, 1u), HistoryRow.Clip(recent[0]), HistoryRow.Section(R.string.tab_snippets, 1u), HistoryRow.Snippet(snippet)),
            rows,
        )
    }

    @Test
    fun `empty search shows the empty placeholder instead of the overview`() {
        val rows = HistoryUiState(query = "zzz", searchResults = SearchResults(clips = emptyList(), snippets = emptyList())).rows()
        assertEquals(listOf(HistoryRow.Empty(R.string.history_search_empty)), rows)
    }

    @Test
    fun `pending search and missing overview yield no rows so the tab shows its loading state`() {
        assertTrue(HistoryUiState(query = "abc").rows().isEmpty())
        assertTrue(HistoryUiState(loading = true).rows().isEmpty())
    }

    @Test
    fun `empty overview collapses into a single empty placeholder`() {
        val empty = overview.copy(pinned = emptyList(), visibleHistory = emptyList(), foldGroups = emptyList())
        assertEquals(listOf(HistoryRow.Empty(R.string.history_empty_title)), HistoryUiState(overview = empty).rows())
    }

    @Test
    fun `fold group label shows the rank range`() {
        assertEquals("3–12", Formats.foldGroupLabel(groups[0]))
    }
}
