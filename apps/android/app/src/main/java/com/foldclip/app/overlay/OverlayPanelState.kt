package com.foldclip.app.overlay

/** State machine for the floating mini panel; load results are tagged with the query they answer. */
data class OverlayPanelState(
    val isOpen: Boolean = false,
    val query: String = "",
    val content: OverlayPanelContent = OverlayPanelContent(),
    val loading: Boolean = false,
    val error: String? = null,
) {
    val isSearching: Boolean get() = query.isNotBlank()

    fun opened(): OverlayPanelState = OverlayPanelState(isOpen = true, loading = true)

    fun closed(): OverlayPanelState = OverlayPanelState()

    fun withQuery(nextQuery: String): OverlayPanelState {
        if (!isOpen || nextQuery == query) return this
        return copy(
            query = nextQuery,
            content = OverlayPanelContent(),
            loading = true,
            error = null,
        )
    }

    fun withContent(sourceQuery: String, nextContent: OverlayPanelContent): OverlayPanelState {
        if (!isOpen || sourceQuery != query) return this
        return copy(content = nextContent, loading = false, error = null)
    }

    fun withError(sourceQuery: String, message: String): OverlayPanelState {
        if (!isOpen || sourceQuery != query) return this
        return copy(content = OverlayPanelContent(), loading = false, error = message)
    }
}
