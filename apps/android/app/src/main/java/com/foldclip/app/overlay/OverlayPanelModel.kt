package com.foldclip.app.overlay

import uniffi.foldclip_ffi.ClipSummary
import uniffi.foldclip_ffi.HistoryOverview
import uniffi.foldclip_ffi.SearchResults
import uniffi.foldclip_ffi.SnippetSummary

/** One tappable row in the floating panel; rows carry only summaries, never full payloads. */
sealed interface OverlayPanelRow {
    data class Clip(val clip: ClipSummary) : OverlayPanelRow
    data class Snippet(val snippet: SnippetSummary) : OverlayPanelRow
}

enum class OverlayPanelSection { Pinned, Recent, Snippets, SearchClips, SearchSnippets }

data class OverlayPanelGroup(val section: OverlayPanelSection, val rows: List<OverlayPanelRow>)

data class OverlayPanelContent(val groups: List<OverlayPanelGroup> = emptyList()) {
    val isEmpty: Boolean get() = groups.isEmpty()
}

/** Builds bounded browse/search rows from lightweight summaries only (previews + thumbnails). */
object OverlayPanelModel {
    const val PINNED_LIMIT = 20
    const val RECENT_LIMIT = 8
    const val SNIPPET_LIMIT = 20
    const val SEARCH_LIMIT: UInt = 20u

    fun browse(overview: HistoryOverview?, snippets: List<SnippetSummary>): OverlayPanelContent {
        val groups = buildList {
            val pinned = overview?.pinned.orEmpty().take(PINNED_LIMIT)
            if (pinned.isNotEmpty()) {
                add(OverlayPanelGroup(OverlayPanelSection.Pinned, pinned.map { OverlayPanelRow.Clip(it) }))
            }
            val recent = overview?.visibleHistory.orEmpty().take(RECENT_LIMIT)
            if (recent.isNotEmpty()) {
                add(OverlayPanelGroup(OverlayPanelSection.Recent, recent.map { OverlayPanelRow.Clip(it) }))
            }
            val enabledSnippets = snippets.filter { it.enabled }.take(SNIPPET_LIMIT)
            if (enabledSnippets.isNotEmpty()) {
                add(OverlayPanelGroup(OverlayPanelSection.Snippets, enabledSnippets.map { OverlayPanelRow.Snippet(it) }))
            }
        }
        return OverlayPanelContent(groups)
    }

    fun search(results: SearchResults?): OverlayPanelContent {
        if (results == null) return OverlayPanelContent()
        val groups = buildList {
            if (results.clips.isNotEmpty()) {
                add(OverlayPanelGroup(OverlayPanelSection.SearchClips, results.clips.map { OverlayPanelRow.Clip(it) }))
            }
            val enabledSnippets = results.snippets.filter { it.enabled }
            if (enabledSnippets.isNotEmpty()) {
                add(OverlayPanelGroup(OverlayPanelSection.SearchSnippets, enabledSnippets.map { OverlayPanelRow.Snippet(it) }))
            }
        }
        return OverlayPanelContent(groups)
    }
}
