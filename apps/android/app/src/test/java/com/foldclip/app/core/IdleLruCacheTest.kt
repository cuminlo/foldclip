package com.foldclip.app.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class IdleLruCacheTest {
    private var now = 0L
    private val cache = IdleLruCache<String, Int>(maxBytes = 10, sizeOf = { it }, clock = { now })

    @Test
    fun `evicts least recently used entries when the byte bound is hit`() {
        cache.put("a", 4)
        cache.put("b", 4)
        assertEquals(4, cache.get("a"))
        cache.put("c", 4)
        assertNull(cache.get("b"))
        assertEquals(4, cache.get("a"))
        assertEquals(4, cache.get("c"))
        assertEquals(8, cache.sizeBytes)
    }

    @Test
    fun `replacing an entry accounts for the new size`() {
        cache.put("a", 4)
        cache.put("a", 6)
        assertEquals(6, cache.sizeBytes)
        assertEquals(6, cache.get("a"))
    }

    @Test
    fun `oversized values are not retained`() {
        assertNull(cache.put("big", 11))
        assertEquals(0, cache.sizeBytes)
        assertNull(cache.get("big"))
    }

    @Test
    fun `trimIdle only evicts entries idle for longer than the window`() {
        cache.put("a", 2)
        now = 1_000
        cache.put("b", 2)
        now = 5_000
        assertEquals(1, cache.trimIdle(idleMs = 4_000, nowMs = now))
        assertNull(cache.get("a"))
        assertEquals(2, cache.get("b"))
    }

    @Test
    fun `clear releases every entry`() {
        cache.put("a", 2)
        cache.clear()
        assertEquals(0, cache.sizeBytes)
        assertNull(cache.get("a"))
    }
}
