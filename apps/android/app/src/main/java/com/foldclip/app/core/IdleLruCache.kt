package com.foldclip.app.core

/**
 * Byte-bounded LRU for decoded thumbnails. Entries also expire once they have not been read for
 * longer than an idle window, so a backgrounded session releases bitmaps without waiting for the
 * size bound to be hit. Not thread-safe; callers confine access (see `ThumbnailCache`).
 */
class IdleLruCache<K, V>(
    private val maxBytes: Int,
    private val sizeOf: (V) -> Int,
    private val clock: () -> Long = System::currentTimeMillis,
) {
    init {
        require(maxBytes > 0) { "maxBytes must be positive" }
    }

    private class Entry<V>(val value: V, val size: Int, var lastAccessMs: Long)

    private val entries = LinkedHashMap<K, Entry<V>>(16, 0.75f, true)
    private var totalSize = 0

    val sizeBytes: Int
        get() = totalSize

    fun get(key: K): V? {
        val entry = entries[key] ?: return null
        entry.lastAccessMs = clock()
        return entry.value
    }

    /** Returns the previous value for [key]; values larger than the bound are not retained. */
    fun put(key: K, value: V): V? {
        val size = sizeOf(value)
        val previous = entries.remove(key)
        if (previous != null) totalSize -= previous.size
        if (size > maxBytes) return previous?.value

        val iterator = entries.entries.iterator()
        while (totalSize + size > maxBytes && iterator.hasNext()) {
            totalSize -= iterator.next().value.size
            iterator.remove()
        }
        entries[key] = Entry(value, size, clock())
        totalSize += size
        return previous?.value
    }

    /** Evicts entries idle for longer than [idleMs]; returns how many were removed. */
    fun trimIdle(idleMs: Long, nowMs: Long = clock()): Int {
        var removed = 0
        val iterator = entries.entries.iterator()
        while (iterator.hasNext()) {
            val entry = iterator.next().value
            if (nowMs - entry.lastAccessMs > idleMs) {
                totalSize -= entry.size
                iterator.remove()
                removed++
            }
        }
        return removed
    }

    fun clear() {
        entries.clear()
        totalSize = 0
    }
}
