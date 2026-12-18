package com.foldclip.app.core

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import uniffi.foldclip_ffi.CoreEvent

/** Outcome of running work against the runtime's open session or a temporarily opened one. */
sealed interface CoreSessionUse<out T> {
    data class Completed<T>(val value: T) : CoreSessionUse<T>
    data object Uninitialized : CoreSessionUse<Nothing>
    data class OpenFailed(val message: String) : CoreSessionUse<Nothing>
}

/**
 * Process-wide owner of the single CoreEngine session. The main screen and the capture entry
 * points (foreground focus, Quick Settings trampoline, share sheet) share one runner so two
 * engines never touch the same Sync Folder or Local Cache. [CoreEngineRunner.close] is permanent,
 * so the runtime swaps in a fresh runner after closing while keeping the same event dispatcher.
 */
class FoldclipCoreRuntime(
    private val eventDispatcher: CoreEventDispatcher = CoreEventDispatcher(),
    private val runnerFactory: (CoreEventDispatcher) -> CoreEngineRunner = { CoreEngineRunner(it) },
) {
    private val mutex = Mutex()
    private val closeScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    @Volatile
    private var runner: CoreEngineRunner = runnerFactory(eventDispatcher)

    @Volatile
    private var currentRepository: FoldclipRepository = FoldclipRepository(runner)

    @Volatile
    private var sessionOpen: Boolean = false

    val events: SharedFlow<CoreEvent> get() = eventDispatcher.events

    /** Repository bound to the current runner; capture code reads it inside a session helper. */
    val repository: FoldclipRepository get() = currentRepository

    suspend fun open(
        syncFolderPath: String,
        cacheDirPath: String,
        beforeOpen: () -> Unit = {},
    ): CoreOpenResult = mutex.withLock {
        val result = runner.open(syncFolderPath, cacheDirPath, beforeOpen)
        sessionOpen = result is CoreOpenResult.Opened
        result
    }

    suspend fun readCoreVersion(): String? = runner.readCoreVersion()

    suspend fun close() {
        mutex.withLock {
            runner.close()
            resetRunnerLocked()
        }
    }

    /** Fire-and-forget close for activity/ViewModel teardown. */
    fun closeAsync() {
        closeScope.launch { close() }
    }

    /**
     * Runs [block] against the open session. If none is open, [syncFolderPath] is opened for the
     * call and closed afterward. The mutex stays held for the whole block so the main screen
     * cannot close the engine mid-capture and captures cannot swap sessions under the UI.
     */
    suspend fun <T> withSessionOrOpen(
        syncFolderPath: String?,
        cacheDirPath: String,
        block: suspend (FoldclipRepository) -> T,
    ): CoreSessionUse<T> = mutex.withLock {
        if (sessionOpen) {
            return@withLock CoreSessionUse.Completed(block(currentRepository))
        }
        val path = syncFolderPath ?: return@withLock CoreSessionUse.Uninitialized
        when (val result = runner.open(path, cacheDirPath)) {
            is CoreOpenResult.Opened -> {
                sessionOpen = true
                try {
                    CoreSessionUse.Completed(block(currentRepository))
                } finally {
                    closeTemporaryRunnerLocked()
                }
            }

            is CoreOpenResult.Failed -> CoreSessionUse.OpenFailed(result.message)
        }
    }

    /** Runs [block] against the already-open session, serialized with open/close. */
    suspend fun <T> withOpenSession(block: suspend (FoldclipRepository) -> T): T? = mutex.withLock {
        if (!sessionOpen) return@withLock null
        block(currentRepository)
    }

    private suspend fun closeTemporaryRunnerLocked() {
        try {
            runner.close()
        } catch (e: CancellationException) {
            throw e
        } catch (_: Throwable) {
            // Closing a temporary capture session is best effort; the next open swaps the runner.
        }
        resetRunnerLocked()
    }

    private fun resetRunnerLocked() {
        sessionOpen = false
        val fresh = runnerFactory(eventDispatcher)
        runner = fresh
        currentRepository = FoldclipRepository(fresh)
    }
}

/** Process-wide shared runtime used by the main screen and every capture channel. */
object FoldclipCore {
    val shared: FoldclipCoreRuntime by lazy { FoldclipCoreRuntime() }
}
