package com.foldclip.app.overlay

import com.foldclip.app.core.TestFixtures
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.foldclip_ffi.ClipZone
import uniffi.foldclip_ffi.SearchResults

class OverlayPanelModelTest {
    @Test
    fun browseListsPinnedRecentVisibleAndEnabledSnippets() {
        val pinned = TestFixtures.clip("pin-1", zone = ClipZone.PINNED, preview = "固定内容")
        val recent = (0 until 10).map { TestFixtures.clip("recent-$it", preview = "最近 $it") }
        val disabled = TestFixtures.snippetSummary("disabled").copy(enabled = false)
        val enabled = TestFixtures.snippetSummary("enabled", title = "签名")
        val overview = TestFixtures.overview(pinned = listOf(pinned), visible = recent)

        val content = OverlayPanelModel.browse(overview, listOf(disabled, enabled))

        assertEquals(
            listOf(OverlayPanelSection.Pinned, OverlayPanelSection.Recent, OverlayPanelSection.Snippets),
            content.groups.map { it.section },
        )
        assertEquals(listOf(OverlayPanelRow.Clip(pinned)), content.groups[0].rows)
        assertEquals(OverlayPanelModel.RECENT_LIMIT, content.groups[1].rows.size)
        assertEquals(listOf(OverlayPanelRow.Snippet(enabled)), content.groups[2].rows)
        assertEquals("最近 0", (content.groups[1].rows.first() as OverlayPanelRow.Clip).clip.previewText)
    }

    @Test
    fun browseOmitsEmptySections() {
        assertTrue(OverlayPanelModel.browse(null, emptyList()).isEmpty)

        val onlySnippets = TestFixtures.overview()
        val content = OverlayPanelModel.browse(onlySnippets, listOf(TestFixtures.snippetSummary("s1")))
        assertEquals(listOf(OverlayPanelSection.Snippets), content.groups.map { it.section })
    }

    @Test
    fun searchSeparatesClipsFromEnabledSnippets() {
        val clipA = TestFixtures.clip("a", preview = "something")
        val enabled = TestFixtures.snippetSummary("s1", title = "查找片段")
        val disabled = TestFixtures.snippetSummary("s2").copy(enabled = false)

        val content = OverlayPanelModel.search(
            SearchResults(clips = listOf(clipA), snippets = listOf(disabled, enabled)),
        )

        assertEquals(
            listOf(OverlayPanelSection.SearchClips, OverlayPanelSection.SearchSnippets),
            content.groups.map { it.section },
        )
        assertEquals(listOf(OverlayPanelRow.Clip(clipA)), content.groups[0].rows)
        assertEquals(listOf(OverlayPanelRow.Snippet(enabled)), content.groups[1].rows)
    }

    @Test
    fun searchWithOnlyDisabledSnippetsIsEmpty() {
        val disabled = TestFixtures.snippetSummary("s2").copy(enabled = false)
        assertTrue(OverlayPanelModel.search(SearchResults(clips = emptyList(), snippets = listOf(disabled))).isEmpty)
        assertTrue(OverlayPanelModel.search(SearchResults(clips = emptyList(), snippets = emptyList())).isEmpty)
    }
}
