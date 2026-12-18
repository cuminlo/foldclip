package com.foldclip.app.core

import uniffi.foldclip_ffi.SnippetGroup
import uniffi.foldclip_ffi.SnippetSummary

/** An `order` value to persist for one item so the core's display sort reproduces the requested sequence. */
data class OrderChange<T>(val item: T, val order: Int)

/**
 * Reorder planning over items the core already returned in display order. Adjacent moves between
 * items with distinct orders need only two writes; anything else is re-indexed `0..n-1`, which
 * is the only sequence guaranteed to survive the core's `(order, title, path)` sort with ties.
 */
object Reordering {
    const val UNCATEGORIZED_GROUP_ID: String = "__uncategorized__"

    val snippetDisplayOrder: Comparator<SnippetSummary> =
        compareBy<SnippetSummary> { it.order }.thenBy { it.title.lowercase() }.thenBy { it.relativePath }
    val groupDisplayOrder: Comparator<SnippetGroup> =
        compareBy<SnippetGroup> { it.id == UNCATEGORIZED_GROUP_ID }.thenBy { it.order }.thenBy { it.name.lowercase() }.thenBy { it.dirName }

    fun snippets(items: List<SnippetSummary>, fromIndex: Int, toIndex: Int): List<OrderChange<SnippetSummary>> = plan(
        items, fromIndex, toIndex,
        orderOf = { it.order },
        withOrder = { item, order -> item.copy(order = order) },
        keyOf = { it.relativePath },
        displayOrder = snippetDisplayOrder,
    )

    /** [items] must exclude the uncategorized group, which the core always keeps last. */
    fun groups(items: List<SnippetGroup>, fromIndex: Int, toIndex: Int): List<OrderChange<SnippetGroup>> = plan(
        items, fromIndex, toIndex,
        orderOf = { it.order },
        withOrder = { item, order -> item.copy(order = order) },
        keyOf = { it.id },
        displayOrder = groupDisplayOrder,
    )

    fun <T, K> plan(
        items: List<T>,
        fromIndex: Int,
        toIndex: Int,
        orderOf: (T) -> Int,
        withOrder: (T, Int) -> T,
        keyOf: (T) -> K,
        displayOrder: Comparator<T>,
    ): List<OrderChange<T>> {
        if (fromIndex == toIndex || fromIndex !in items.indices || toIndex !in items.indices) return emptyList()
        val target = items.toMutableList().apply { add(toIndex, removeAt(fromIndex)) }
        val from = items[fromIndex]
        val to = items[toIndex]
        if (orderOf(from) != orderOf(to)) {
            val swapped = items.mapIndexed { index, item ->
                when (index) {
                    fromIndex -> withOrder(item, orderOf(to))
                    toIndex -> withOrder(item, orderOf(from))
                    else -> item
                }
            }
            if (swapped.sortedWith(displayOrder).map(keyOf) == target.map(keyOf)) {
                return listOf(OrderChange(swapped[fromIndex], orderOf(to)), OrderChange(swapped[toIndex], orderOf(from)))
            }
        }
        return target.mapIndexedNotNull { index, item ->
            if (orderOf(item) != index) OrderChange(withOrder(item, index), index) else null
        }
    }
}
