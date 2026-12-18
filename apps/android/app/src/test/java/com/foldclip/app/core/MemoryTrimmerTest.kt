@file:OptIn(kotlinx.coroutines.ExperimentalCoroutinesApi::class)

package com.foldclip.app.core

import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Test

class MemoryTrimmerTest {
    @Test
    fun `trims once after the idle window elapses in the background`() = runTest {
        var trims = 0
        val trimmer = MemoryTrimmer(backgroundScope, idleDelayMs = 15_000) { trims++ }

        trimmer.onAppBackgrounded()
        advanceTimeBy(14_999)
        runCurrent()
        assertEquals(0, trims)

        advanceTimeBy(1)
        runCurrent()
        assertEquals(1, trims)

        advanceTimeBy(60_000)
        runCurrent()
        assertEquals(1, trims)
    }

    @Test
    fun `returning to the foreground cancels the pending trim`() = runTest {
        var trims = 0
        val trimmer = MemoryTrimmer(backgroundScope, idleDelayMs = 15_000) { trims++ }

        trimmer.onAppBackgrounded()
        advanceTimeBy(5_000)
        trimmer.onAppForegrounded()
        advanceTimeBy(60_000)
        runCurrent()

        assertEquals(0, trims)
    }

    @Test
    fun `re-entering the background restarts the idle window`() = runTest {
        var trims = 0
        val trimmer = MemoryTrimmer(backgroundScope, idleDelayMs = 15_000) { trims++ }

        trimmer.onAppBackgrounded()
        advanceTimeBy(10_000)
        trimmer.onAppForegrounded()
        trimmer.onAppBackgrounded()
        advanceTimeBy(10_000)
        runCurrent()
        assertEquals(0, trims)

        advanceTimeBy(5_000)
        runCurrent()
        assertEquals(1, trims)
    }

    @Test
    fun `trimNow trims immediately`() = runTest {
        var trims = 0
        val trimmer = MemoryTrimmer(backgroundScope, idleDelayMs = 15_000) { trims++ }

        trimmer.trimNow()
        runCurrent()

        assertEquals(1, trims)
    }
}
