@file:OptIn(kotlinx.coroutines.ExperimentalCoroutinesApi::class)

package com.foldclip.app.core

import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.flow.collect
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test
import uniffi.foldclip_ffi.CoreEvent

class CoreEventDispatcherTest {
    @Test
    fun deliversEventsToCollector() = runTest {
        val dispatcher = CoreEventDispatcher(extraBufferCapacity = 4)
        val received = mutableListOf<CoreEvent>()
        val job = launch(start = CoroutineStart.UNDISPATCHED) {
            dispatcher.events.collect { received += it }
        }

        val history = CoreEvent.HistoryChanged(added = 1u, updated = 2u, removed = 3u)
        val conflict = CoreEvent.ConflictDetected(
            relativePath = "history/2026-12.json",
            message = "conflict copy created",
        )
        dispatcher.onEvent(history)
        dispatcher.onEvent(conflict)
        runCurrent()

        assertEquals(listOf(history, conflict), received)
        job.cancel()
    }

    @Test
    fun boundedBufferKeepsNewestEventsWithoutBlocking() = runTest {
        val dispatcher = CoreEventDispatcher(extraBufferCapacity = 2)
        val received = mutableListOf<CoreEvent>()
        val job = launch(start = CoroutineStart.UNDISPATCHED) {
            dispatcher.events.collect { received += it }
        }

        val events = listOf(
            CoreEvent.PinnedChanged(added = 1u, updated = 0u, removed = 0u),
            CoreEvent.SnippetsChanged(added = 2u, updated = 0u, removed = 0u),
            CoreEvent.ConfigWarning(field = "some_field", message = "warning"),
            CoreEvent.PinnedChanged(added = 3u, updated = 0u, removed = 0u),
        )
        events.forEach(dispatcher::onEvent)
        runCurrent()

        assertEquals(events.takeLast(2), received)
        job.cancel()
    }

    @Test
    fun emitsWithoutSubscriberOrBlocking() {
        val dispatcher = CoreEventDispatcher()

        repeat(256) { index ->
            dispatcher.onEvent(CoreEvent.ConflictDetected("path-$index", "message-$index"))
        }
    }

    @Test
    fun rejectsZeroBufferCapacity() {
        assertThrows(IllegalArgumentException::class.java) {
            CoreEventDispatcher(extraBufferCapacity = 0)
        }
    }
}
