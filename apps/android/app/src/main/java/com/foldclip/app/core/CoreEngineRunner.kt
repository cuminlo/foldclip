package com.foldclip.app.core

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import uniffi.foldclip_ffi.CoreEngine
import uniffi.foldclip_ffi.CoreEvent
import uniffi.foldclip_ffi.coreVersion

/**
 * Owns CoreEngine lifecycle off the main thread. Open/close calls are serialized so a ViewModel
 * teardown racing an open cannot leak an engine, and all events are forwarded asynchronously by
 * [eventDispatcher] without ever re-entering CoreEngine on the callback thread. Every engine
 * call goes through [call], which runs on [ioDispatcher] and turns failures into [CoreResult].
 */
class CoreEngineRunner(
    private val eventDispatcher: CoreEventDispatcher,
    private val opener: CoreSessionOpener = CoreSessionOpener { syncFolderPath, cacheDirPath, listener ->
        NativeCoreSession(CoreEngine.`open`(syncFolderPath, cacheDirPath, listener))
    },
    private val versionReader: () -> String = { `coreVersion`() },
    private val ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
    closeDispatcher: CoroutineDispatcher = Dispatchers.IO,
) {
    val events: SharedFlow<CoreEvent> get() = eventDispatcher.events

    private val mutex = Mutex()
    @Volatile private var session: CoreSession? = null
    private var disposed = false
    private val closeScope = CoroutineScope(SupervisorJob() + closeDispatcher)

    suspend fun readCoreVersion(): String? = withContext(ioDispatcher) {
        try {
            versionReader()
        } catch (_: Throwable) {
            null
        }
    }

    /**
     * Opens [syncFolderPath]. [beforeOpen] runs on the IO dispatcher after the previous session is
     * closed and before the new engine is created, so a Local Cache rebuild cannot race either.
     */
    suspend fun open(
        syncFolderPath: String,
        cacheDirPath: String,
        beforeOpen: () -> Unit = {},
    ): CoreOpenResult = withContext(ioDispatcher + NonCancellable) {
        mutex.withLock {
            if (disposed) {
                return@withLock CoreOpenResult.Failed("Core 已关闭，请重新打开应用")
            }
            closeCurrentLocked()

            try {
                beforeOpen()
            } catch (t: Throwable) {
                return@withLock CoreOpenResult.Failed(CoreFailureFormatter.describe(t))
            }

            var opened: CoreSession? = null
            try {
                val newSession = opener.open(syncFolderPath, cacheDirPath, eventDispatcher)
                opened = newSession
                val resolvedSyncFolder = newSession.syncFolderPath
                val resolvedCacheDir = newSession.cacheDirPath
                val version = readVersionSafely()
                session = newSession
                opened = null
                CoreOpenResult.Opened(resolvedSyncFolder, resolvedCacheDir, version)
            } catch (e: CancellationException) {
                opened?.let(::closeQuietly)
                throw e
            } catch (t: Throwable) {
                opened?.let(::closeQuietly)
                CoreOpenResult.Failed(CoreFailureFormatter.describe(t))
            }
        }
    }

    /** Runs one blocking engine call on the IO dispatcher against the current session. */
    suspend fun <T> call(block: (CoreSession) -> T): CoreResult<T> = withContext(ioDispatcher) {
        val current = session ?: return@withContext CoreResult.Unavailable
        try {
            CoreResult.Ok(block(current))
        } catch (e: CancellationException) {
            throw e
        } catch (t: Throwable) {
            CoreResult.Failed(CoreFailureFormatter.describe(t))
        }
    }

    suspend fun close() {
        withContext(ioDispatcher + NonCancellable) {
            mutex.withLock {
                disposed = true
                closeCurrentLocked()
            }
        }
    }

    /** Fire-and-forget close for ViewModel.onCleared(), which cannot launch on viewModelScope. */
    fun closeAsync() {
        closeScope.launch { close() }
    }

    private fun closeCurrentLocked() {
        val current = session ?: return
        session = null
        closeQuietly(current)
    }

    private fun closeQuietly(target: CoreSession) {
        try {
            target.close()
        } catch (_: Throwable) {
            // Closing is best effort; the ViewModel still reports the failed/closed state.
        }
    }

    private fun readVersionSafely(): String = try {
        versionReader()
    } catch (_: Throwable) {
        "未知"
    }
}
