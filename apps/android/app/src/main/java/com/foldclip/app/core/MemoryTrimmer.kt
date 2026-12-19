package com.foldclip.app.core

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * Trims memory when the app stays in the background for [idleDelayMs], and immediately on
 * `onTrimMemory`. Returning to the foreground cancels the pending trim so a quick app switch
 * never pays for a cold cache.
 */
class MemoryTrimmer(
    private val scope: CoroutineScope,
    private val idleDelayMs: Long = DEFAULT_IDLE_DELAY_MS,
    private val onTrim: suspend () -> Unit,
) {
    private var idleJob: Job? = null

    fun onAppBackgrounded() {
        idleJob?.cancel()
        idleJob = scope.launch {
            delay(idleDelayMs)
            onTrim()
        }
    }

    fun onAppForegrounded() {
        idleJob?.cancel()
        idleJob = null
    }

    fun trimNow() {
        idleJob?.cancel()
        idleJob = null
        scope.launch { onTrim() }
    }

    companion object {
        const val DEFAULT_IDLE_DELAY_MS: Long = 15_000
    }
}
