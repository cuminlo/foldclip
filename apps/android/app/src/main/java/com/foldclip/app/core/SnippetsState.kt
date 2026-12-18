package com.foldclip.app.core

import uniffi.foldclip_ffi.Snippet
import uniffi.foldclip_ffi.SnippetGroup

sealed interface SnippetRow {
    data class Group(val group: SnippetGroup, val collapsed: Boolean, val count: Int) : SnippetRow
    /** [position] is -1 while a search filter is active, which disables the move actions. */
    data class Item(
        val snippet: Snippet,
        val hasConflict: Boolean,
        val groupId: String = "",
        val position: Int = -1,
        val groupSize: Int = 0,
    ) : SnippetRow
    data class Message(val text: String) : SnippetRow
}

/** Snippets tab state over the full group catalog plus every snippet (enabled or not). */
data class SnippetsUiState(
    val query: String = "",
    val groups: List<SnippetGroup> = emptyList(),
    val snippets: List<Snippet> = emptyList(),
    val collapsedGroups: Set<String> = emptySet(),
    val loading: Boolean = false,
    val error: String? = null,
    /** Snippet paths announced through `ConflictDetected` since the last catalog reload. */
    val conflictPaths: Set<String> = emptySet(),
) {
    val isSearching: Boolean get() = query.isNotBlank()

    fun toggleGroup(groupId: String): SnippetsUiState =
        copy(collapsedGroups = if (groupId in collapsedGroups) collapsedGroups - groupId else collapsedGroups + groupId)

    fun withCatalog(groups: List<SnippetGroup>, snippets: List<Snippet>): SnippetsUiState = copy(
        groups = groups,
        snippets = snippets,
        loading = false,
        error = null,
        collapsedGroups = collapsedGroups.intersect(groups.map { it.id }.toSet()),
    )

    fun snippetsIn(groupId: String): List<Snippet> = snippets.filter { it.summary.groupId == groupId }

    private fun matches(snippet: Snippet, needle: String): Boolean =
        snippet.summary.title.contains(needle, ignoreCase = true) || snippet.body.contains(needle, ignoreCase = true)

    val conflictCount: Int
        get() = (snippets.filter { it.summary.hasConflict }.map { it.summary.relativePath } + conflictPaths).toSet().size

    fun rows(): List<SnippetRow> {
        if (groups.isEmpty()) return listOf(SnippetRow.Message(if (loading) "正在加载…" else "尚未创建 Snippet Group"))
        val needle = query.trim()
        return buildList<SnippetRow> {
            for (group in groups) {
                val items = snippetsIn(group.id)
                val shown = if (needle.isEmpty()) items else items.filter { matches(it, needle) }
                if (needle.isNotEmpty() && shown.isEmpty()) continue
                val collapsed = group.id in collapsedGroups && needle.isEmpty()
                add(SnippetRow.Group(group, collapsed, shown.size))
                if (!collapsed) {
                    shown.forEachIndexed { index, item ->
                        add(
                            SnippetRow.Item(
                                snippet = item,
                                hasConflict = item.summary.hasConflict || item.summary.relativePath in conflictPaths,
                                groupId = group.id,
                                position = if (needle.isEmpty()) index else -1,
                                groupSize = shown.size,
                            ),
                        )
                    }
                }
            }
            if (isEmpty()) add(SnippetRow.Message("没有匹配的片段"))
        }
    }
}
