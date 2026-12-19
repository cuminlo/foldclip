package com.foldclip.app.core

import uniffi.foldclip_ffi.ClipSummary
import uniffi.foldclip_ffi.FoldGroup
import uniffi.foldclip_ffi.HistoryOverview
import uniffi.foldclip_ffi.SearchResults
import uniffi.foldclip_ffi.SnippetSummary

sealed interface HistoryRow {
    data class Section(val title: String, val count: UInt) : HistoryRow
    data class Clip(val clip: ClipSummary) : HistoryRow
    data class Snippet(val snippet: SnippetSummary) : HistoryRow
    data class Fold(val group: FoldGroup, val expanded: Boolean, val loading: Boolean) : HistoryRow
    data class Message(val text: String) : HistoryRow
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

    fun rows(): List<HistoryRow> {
        if (isSearching) {
            val results = searchResults ?: return listOf(HistoryRow.Message("正在搜索…"))
            return buildList<HistoryRow> {
                if (results.clips.isNotEmpty()) {
                    add(HistoryRow.Section("剪贴记录", results.clips.size.toUInt()))
                    results.clips.forEach { add(HistoryRow.Clip(it)) }
                }
                if (results.snippets.isNotEmpty()) {
                    add(HistoryRow.Section("片段", results.snippets.size.toUInt()))
                    results.snippets.forEach { add(HistoryRow.Snippet(it)) }
                }
                if (isEmpty()) add(HistoryRow.Message("没有匹配的内容"))
            }
        }
        val current = overview ?: return listOf(HistoryRow.Message(if (loading) "正在加载…" else "尚未打开 Sync Folder"))
        return buildList<HistoryRow> {
            if (current.pinned.isNotEmpty()) {
                add(HistoryRow.Section("已固定", current.pinned.size.toUInt()))
                current.pinned.forEach { add(HistoryRow.Clip(it)) }
            }
            add(HistoryRow.Section("最近", current.visibleHistory.size.toUInt()))
            if (current.visibleHistory.isEmpty()) add(HistoryRow.Message("暂无历史记录"))
            current.visibleHistory.forEach { add(HistoryRow.Clip(it)) }
            current.foldGroups.forEach { group ->
                val expanded = group.index in expandedGroups
                add(HistoryRow.Fold(group, expanded, loading = group.index in loadingGroups))
                if (expanded) groupClips[group.index]?.forEach { add(HistoryRow.Clip(it)) }
            }
        }
    }
}
