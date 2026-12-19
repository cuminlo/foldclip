@file:OptIn(kotlinx.coroutines.ExperimentalCoroutinesApi::class)

package com.foldclip.app.core

import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.flow.collect
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.foldclip_ffi.CoreEvent
import uniffi.foldclip_ffi.CoreEventListener
import uniffi.foldclip_ffi.CoreException

class CoreEngineRunnerTest {
    private class FakeSession(
        override val syncFolderPath: String,
        override val cacheDirPath: String,
        val onClose: () -> Unit = {},
    ) : StubCoreSession() {
        var closeCount = 0
            private set

        override fun close() {
            closeCount += 1
            onClose()
        }
    }

    @Test
    fun openReturnsResolvedPathsAndVersion() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val fakeSession = FakeSession("/sync", "/cache/foldclip")
        var openedArgs: Triple<String, String, CoreEventListener>? = null
        val runner = CoreEngineRunner(
            eventDispatcher = CoreEventDispatcher(),
            opener = CoreSessionOpener { syncPath, cachePath, listener ->
                openedArgs = Triple(syncPath, cachePath, listener)
                fakeSession
            },
            versionReader = { "0.2.1" },
            ioDispatcher = dispatcher,
            closeDispatcher = dispatcher,
        )

        val result = runner.open("/sync", "/cache/foldclip")

        assertEquals(
            CoreOpenResult.Opened("/sync", "/cache/foldclip", "0.2.1"),
            result,
        )
        assertEquals("/sync", openedArgs?.first)
        assertEquals("/cache/foldclip", openedArgs?.second)
    }

    @Test
    fun openingNewFolderClosesPreviousSessionFirst() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val closed = mutableListOf<String>()
        var sessionIndex = 0
        val runner = CoreEngineRunner(
            eventDispatcher = CoreEventDispatcher(),
            opener = CoreSessionOpener { syncPath, cachePath, _ ->
                sessionIndex += 1
                FakeSession(syncPath, cachePath) { closed += syncPath }
            },
            versionReader = { "0.2.1" },
            ioDispatcher = dispatcher,
            closeDispatcher = dispatcher,
        )

        runner.open("/sync-a", "/cache/foldclip")
        runner.open("/sync-b", "/cache/foldclip")

        assertEquals(listOf("/sync-a"), closed)
        assertEquals(2, sessionIndex)
    }

    @Test
    fun failedOpenClosesPartiallyOpenedSessionAndReportsError() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        var closeCount = 0
        val runner = CoreEngineRunner(
            eventDispatcher = CoreEventDispatcher(),
            opener = CoreSessionOpener { _, _, _ ->
                object : StubCoreSession() {
                    override val syncFolderPath: String
                        get() = throw CoreExceptionProxy.ioFailure("permission denied")
                    override val cacheDirPath: String = "/cache/foldclip"
                    override fun close() {
                        closeCount += 1
                    }
                }
            },
            versionReader = { "0.2.1" },
            ioDispatcher = dispatcher,
            closeDispatcher = dispatcher,
        )

        val result = runner.open("/sync", "/cache/foldclip")

        assertTrue(result is CoreOpenResult.Failed)
        assertTrue((result as CoreOpenResult.Failed).message.contains("permission denied"))
        assertEquals(1, closeCount)
    }

    @Test
    fun closeDisposesRunnerAndSubsequentOpenFailsWithoutTouchingOpener() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val session = FakeSession("/sync", "/cache/foldclip")
        var openCalls = 0
        val runner = CoreEngineRunner(
            eventDispatcher = CoreEventDispatcher(),
            opener = CoreSessionOpener { _, _, _ ->
                openCalls += 1
                session
            },
            versionReader = { "0.2.1" },
            ioDispatcher = dispatcher,
            closeDispatcher = dispatcher,
        )

        runner.open("/sync", "/cache/foldclip")
        runner.close()
        runner.close()
        val result = runner.open("/sync", "/cache/foldclip")

        assertEquals(1, session.closeCount)
        assertEquals(1, openCalls)
        assertTrue(result is CoreOpenResult.Failed)
    }

    @Test
    fun closeAsyncClosesSessionOnCloseDispatcher() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val session = FakeSession("/sync", "/cache/foldclip")
        val runner = CoreEngineRunner(
            eventDispatcher = CoreEventDispatcher(),
            opener = CoreSessionOpener { _, _, _ -> session },
            versionReader = { "0.2.1" },
            ioDispatcher = dispatcher,
            closeDispatcher = dispatcher,
        )
        runner.open("/sync", "/cache/foldclip")

        runner.closeAsync()
        advanceUntilIdle()

        assertEquals(1, session.closeCount)
    }

    @Test
    fun eventsFromNativeListenerAreForwardedAsynchronously() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        var capturedListener: CoreEventListener? = null
        val engineRunner = CoreEngineRunner(
            eventDispatcher = CoreEventDispatcher(extraBufferCapacity = 4),
            opener = CoreSessionOpener { _, _, listener ->
                capturedListener = listener
                FakeSession("/sync", "/cache/foldclip")
            },
            versionReader = { "0.2.1" },
            ioDispatcher = dispatcher,
            closeDispatcher = dispatcher,
        )
        val received = mutableListOf<CoreEvent>()
        val collector = launch(start = CoroutineStart.UNDISPATCHED) {
            engineRunner.events.collect { received += it }
        }
        engineRunner.open("/sync", "/cache/foldclip")

        val event = CoreEvent.HistoryChanged(added = 4u, updated = 0u, removed = 1u)
        capturedListener!!.onEvent(event)
        runCurrent()

        assertEquals(listOf(event), received)
        collector.cancel()
    }

    @Test
    fun versionReaderFailureIsContained() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val runner = CoreEngineRunner(
            eventDispatcher = CoreEventDispatcher(),
            opener = CoreSessionOpener { _, _, _ -> FakeSession("/sync", "/cache/foldclip") },
            versionReader = { error("native library unavailable") },
            ioDispatcher = dispatcher,
            closeDispatcher = dispatcher,
        )

        assertNull(runner.readCoreVersion())
        val opened = runner.open("/sync", "/cache/foldclip")
        assertTrue(opened is CoreOpenResult.Opened)
        assertEquals("未知", (opened as CoreOpenResult.Opened).coreVersion)
    }

    @Test
    fun callReportsUnavailableWithoutSessionAndFailedForEngineErrors() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val runner = CoreEngineRunner(
            eventDispatcher = CoreEventDispatcher(),
            opener = CoreSessionOpener { _, _, _ -> FakeCoreSession() },
            versionReader = { "0.2.1" },
            ioDispatcher = dispatcher,
        )
        assertEquals(CoreResult.Unavailable, runner.call { it.trimMemory() })

        runner.open("/sync", "/cache")
        assertEquals(CoreResult.Ok(Unit), runner.call { it.trimMemory() })
        val failure = runner.call { it.loadClipText("missing.md") }
        assertTrue(failure is CoreResult.Failed)

        runner.close()
        assertEquals(CoreResult.Unavailable, runner.call { it.trimMemory() })
    }

    @Test
    fun openRunsBeforeOpenAfterClosingPreviousSessionAndSkipsOpenerWhenItFails() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val timeline = mutableListOf<String>()
        var openerCalls = 0
        val runner = CoreEngineRunner(
            eventDispatcher = CoreEventDispatcher(),
            opener = CoreSessionOpener { sync, _, _ ->
                openerCalls += 1
                FakeCoreSession().also { timeline += "open:$sync" }
            },
            versionReader = { "0.2.1" },
            ioDispatcher = dispatcher,
        )
        runner.open("/a", "/cache")
        timeline.clear()

        val result = runner.open("/b", "/cache", beforeOpen = { timeline += "beforeOpen" })
        assertTrue(result is CoreOpenResult.Opened)
        assertEquals(listOf("beforeOpen", "open:/b"), timeline)

        timeline.clear()
        val failed = runner.open("/c", "/cache", beforeOpen = {
            timeline += "beforeOpen"
            throw IllegalStateException("cache busy")
        })
        assertTrue(failed is CoreOpenResult.Failed)
        assertEquals(listOf("beforeOpen"), timeline)
        assertEquals(2, openerCalls)
    }

    @Test
    fun failedBeforeOpenLeavesNoSessionBehind() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val runner = CoreEngineRunner(
            eventDispatcher = CoreEventDispatcher(),
            opener = CoreSessionOpener { _, _, _ -> FakeCoreSession() },
            versionReader = { "0.2.1" },
            ioDispatcher = dispatcher,
        )
        runner.open("/a", "/cache")
        runner.open("/b", "/cache") { throw IllegalStateException("boom") }
        assertEquals(CoreResult.Unavailable, runner.call { it.stats() })
    }

    private object CoreExceptionProxy {
        fun ioFailure(message: String): Throwable = CoreException.Io(message)
    }
}
