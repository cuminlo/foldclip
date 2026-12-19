package com.foldclip.app.core

import uniffi.foldclip_ffi.SnippetGroup
import uniffi.foldclip_ffi.SnippetSummary

/** Virtual group id owned by the core for snippets stored directly under `snippets/`. */
const val UNCATEGORIZED_GROUP_ID: String = "__uncategorized__"

sealed interface SnippetRow {
    data class Group(val group: SnippetGroup, val collapsed: Boolean, val count: Int) : SnippetRow

    /** [position] is -1 while a search filter is active, which disables the move actions. */
    data class Item(
        val snippet: SnippetSummary,
        val hasConflict: Boolean,
        val groupId: String = "",
        val position: Int = -1,
        val groupSize: Int = 0,
    ) : SnippetRow

    data class Message(val text: String) : SnippetRow
}

/**
 * Snippets tab state over lightweight summaries plus the full group catalog.
 *
 * Search filtering is owned by the core (`search` with `SearchScope.SnippetsOnly`); the view
 * model stores the returned summaries in [searchResults] and the UI only groups them for display.
 */
data class SnippetsUiState(
    val query: String = "",
    val groups: List<SnippetGroup> = emptyList(),
    val snippets: List<SnippetSummary> = emptyList(),
    val searchResults: List<SnippetSummary>? = null,
    val collapsedGroups: Set<String> = emptySet(),
    val loading: Boolean = false,
    val error: String? = null,
    /** Snippet paths announced through `ConflictDetected` since the last catalog reload. */
    val conflictPaths: Set<String> = emptySet(),
) {
    val isSearching: Boolean get() = query.isNotBlank()

    fun toggleGroup(groupId: String): SnippetsUiState =
        copy(collapsedGroups = if (groupId in collapsedGroups) collapsedGroups - groupId else collapsedGroups + groupId)

    fun withCatalog(groups: List<SnippetGroup>, snippets: List<SnippetSummary>): SnippetsUiState = copy(
        groups = groups,
        snippets = snippets,
        loading = false,
        error = null,
        collapsedGroups = collapsedGroups.intersect(groups.map { it.id }.toSet()),
    )

    fun withSearchResults(query: String, results: List<SnippetSummary>): SnippetsUiState =
        if (this.query == query) copy(searchResults = results) else this

    fun snippetsIn(groupId: String): List<SnippetSummary> = snippets.filter { it.groupId == groupId }

    val conflictCount: Int
        get() = (snippets.filter { it.hasConflict }.map { it.relativePath } + conflictPaths).toSet().size

    fun rows(): List<SnippetRow> {
        if (groups.isEmpty()) return listOf(SnippetRow.Message(if (loading) "正在加载…" else "尚未创建 Snippet Group"))
        val needle = query.trim()
        return buildList<SnippetRow> {
            if (needle.isNotEmpty()) {
                val results = searchResults
                if (results == null) {
                    add(SnippetRow.Message("正在搜索…"))
                    return@buildList
                }
                val byGroup = results.groupBy { it.groupId }
                for (group in groups) {
                    val shown = byGroup[group.id] ?: continue
                    add(SnippetRow.Group(group, collapsed = false, count = shown.size))
                    shown.forEach { item ->
                        add(
                            SnippetRow.Item(
                                snippet = item,
                                hasConflict = item.hasConflict || item.relativePath in conflictPaths,
                                groupId = group.id,
                                position = -1,
                                groupSize = shown.size,
                            ),
                        )
                    }
                }
                if (isEmpty()) add(SnippetRow.Message("没有匹配的片段"))
                return@buildList
            }
            for (group in groups) {
                val items = snippetsIn(group.id)
                val collapsed = group.id in collapsedGroups
                add(SnippetRow.Group(group, collapsed, items.size))
                if (!collapsed) {
                    items.forEachIndexed { index, item ->
                        add(
                            SnippetRow.Item(
                                snippet = item,
                                hasConflict = item.hasConflict || item.relativePath in conflictPaths,
                                groupId = group.id,
                                position = index,
                                groupSize = items.size,
                            ),
                        )
                    }
                }
            }
        }
    }
}
