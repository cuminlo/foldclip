package com.foldclip.app.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class ReorderingTest {
    private fun item(id: String, order: Int) = TestFixtures.snippetSummary(id, order = order)

    @Test
    fun `adjacent moves with distinct orders swap two orders only`() {
        val items = listOf(item("a", 0), item("b", 1), item("c", 2))
        val changes = Reordering.snippets(items, fromIndex = 0, toIndex = 1)
        assertEquals(listOf(OrderChange(item("a", 1), 1), OrderChange(item("b", 0), 0)), changes)
    }

    @Test
    fun `moves that a swap cannot express re-index the whole list`() {
        val items = listOf(item("a", 0), item("b", 1), item("c", 2))
        val changes = Reordering.snippets(items, fromIndex = 0, toIndex = 2)
        assertEquals(listOf(OrderChange(item("b", 0), 0), OrderChange(item("c", 1), 1), OrderChange(item("a", 2), 2)), changes)
    }

    @Test
    fun `equal orders trigger a full re-index`() {
        val items = listOf(item("a", Int.MAX_VALUE), item("b", Int.MAX_VALUE), item("c", Int.MAX_VALUE))
        val changes = Reordering.snippets(items, fromIndex = 2, toIndex = 0)
        assertEquals(listOf(OrderChange(item("c", 0), 0), OrderChange(item("a", 1), 1), OrderChange(item("b", 2), 2)), changes)
    }

    @Test
    fun `re-indexed results reproduce the requested sequence under the core sort`() {
        val items = listOf(item("a", Int.MAX_VALUE), item("b", Int.MAX_VALUE), item("c", Int.MAX_VALUE))
        val changes = Reordering.snippets(items, fromIndex = 1, toIndex = 0)
        val reordered = items.map { original -> changes.firstOrNull { it.item.id == original.id }?.item ?: original }
        assertEquals(listOf("b", "a", "c"), reordered.sortedWith(Reordering.snippetDisplayOrder).map { it.id })
    }

    @Test
    fun `no-op or out-of-range moves produce no changes`() {
        val items = listOf(item("a", 0), item("b", 1))
        assertTrue(Reordering.snippets(items, fromIndex = 1, toIndex = 1).isEmpty())
        assertTrue(Reordering.snippets(items, fromIndex = 0, toIndex = 5).isEmpty())
        assertTrue(Reordering.snippets(items, fromIndex = -1, toIndex = 0).isEmpty())
    }

    @Test
    fun `group moves re-index the movable groups only`() {
        val one = TestFixtures.group("one", order = 0)
        val two = TestFixtures.group("two", order = 1)
        val changes = Reordering.groups(listOf(one, two), fromIndex = 1, toIndex = 0)
        assertEquals(listOf(OrderChange(TestFixtures.group("two", order = 0), 0), OrderChange(TestFixtures.group("one", order = 1), 1)), changes)
    }
}
