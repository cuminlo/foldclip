package com.foldclip.app.core

import androidx.annotation.StringRes
import com.foldclip.app.R
import uniffi.foldclip_ffi.ClipSummary
import uniffi.foldclip_ffi.FoldGroup
import uniffi.foldclip_ffi.HistoryOverview
import uniffi.foldclip_ffi.SearchResults
import uniffi.foldclip_ffi.SnippetSummary

sealed interface HistoryRow {
    /** Section overline; [title] is a string resource and [count] the number of rows beneath it. */
    data class Section(@StringRes val title: Int, val count: UInt) : HistoryRow
    data class Clip(val clip: ClipSummary) : HistoryRow
    data class Snippet(val snippet: SnippetSummary) : HistoryRow
    data class Fold(val group: FoldGroup, val expanded: Boolean, val loading: Boolean) : HistoryRow
    /** Placeholder for a list with nothing to show; the UI resolves [title] into its shared empty state. */
    data class Empty(@StringRes val title: Int) : HistoryRow
}

/**
 * History tab state. The overview only ever holds pinned + visible clips and fold-group
 * metadata; a group's clips are loaded lazily on first expansion and dropped when the group
 * disappears from the overview.
 */
data class HistoryUiState(
    val query: String = "",
    val overview: HistoryOverview? = null,
    val searchResults: SearchResults? = null,
    val searching: Boolean = false,
    val loading: Boolean = false,
    val expandedGroups: Set<UInt> = emptySet(),
    val loadingGroups: Set<UInt> = emptySet(),
    val groupClips: Map<UInt, List<ClipSummary>> = emptyMap(),
    val error: String? = null,
) {
    val isSearching: Boolean get() = query.isNotBlank()

    fun toggleGroup(index: UInt): HistoryUiState =
        copy(expandedGroups = if (index in expandedGroups) expandedGroups - index else expandedGroups + index)

    /** Drops every session-bound value; used when the Sync Folder changes. */
    fun reset(): HistoryUiState =
        HistoryUiState(
            query = query,
            searching = searching,
            error = error,
        )

    /** Keeps only the groups that still exist after a refresh. */
    fun withOverview(value: HistoryOverview): HistoryUiState {
        val live = value.foldGroups.map { it.index }.toSet()
        return copy(
            overview = value,
            loading = false,
            error = null,
            expandedGroups = expandedGroups.intersect(live),
            loadingGroups = loadingGroups.intersect(live),
            groupClips = groupClips.filterKeys { it in live },
        )
    }

    /**
     * Row model for the tab. Loading and pending searches yield no rows: the tab derives its
     * `LoadingState` from [overview] / [searchResults] instead of rendering message rows.
     */
    fun rows(): List<HistoryRow> {
        if (isSearching) {
            val results = searchResults ?: return emptyList()
            return buildList<HistoryRow> {
                if (results.clips.isNotEmpty()) {
                    add(HistoryRow.Section(R.string.tab_history, results.clips.size.toUInt()))
                    results.clips.forEach { add(HistoryRow.Clip(it)) }
                }
                if (results.snippets.isNotEmpty()) {
                    add(HistoryRow.Section(R.string.tab_snippets, results.snippets.size.toUInt()))
                    results.snippets.forEach { add(HistoryRow.Snippet(it)) }
                }
                if (isEmpty()) add(HistoryRow.Empty(R.string.history_search_empty))
            }
        }
        val current = overview ?: return emptyList()
        return buildList<HistoryRow> {
            if (current.pinned.isNotEmpty()) {
                add(HistoryRow.Section(R.string.history_section_pinned, current.pinned.size.toUInt()))
                current.pinned.forEach { add(HistoryRow.Clip(it)) }
            }
            if (current.visibleHistory.isEmpty()) {
                if (current.pinned.isEmpty()) add(HistoryRow.Empty(R.string.history_empty_title))
            } else {
                add(HistoryRow.Section(R.string.history_section_recent, current.visibleHistory.size.toUInt()))
                current.visibleHistory.forEach { add(HistoryRow.Clip(it)) }
            }
            current.foldGroups.forEach { group ->
                val expanded = group.index in expandedGroups
                add(HistoryRow.Fold(group, expanded, loading = group.index in loadingGroups))
                if (expanded) groupClips[group.index]?.forEach { add(HistoryRow.Clip(it)) }
            }
        }
    }
}
