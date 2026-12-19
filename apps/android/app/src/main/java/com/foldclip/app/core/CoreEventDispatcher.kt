package com.foldclip.app.core

import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.asSharedFlow
import uniffi.foldclip_ffi.CoreEvent
import uniffi.foldclip_ffi.CoreEventListener

/**
 * Non-blocking bridge from UniFFI's watcher/call threads to the app's coroutine world.
 *
 * [onEvent] only enqueues into a bounded buffer with DROP_OLDEST, so it never blocks, never waits
 * for the main looper, and never re-enters `CoreEngine`. UI state is collected on Dispatchers.Main.
 */
class CoreEventDispatcher(
    extraBufferCapacity: Int = DEFAULT_BUFFER_CAPACITY,
) : CoreEventListener {
    init {
        require(extraBufferCapacity > 0) { "extraBufferCapacity must be positive" }
    }

    private val _events = MutableSharedFlow<CoreEvent>(
        replay = 0,
        extraBufferCapacity = extraBufferCapacity,
        onBufferOverflow = BufferOverflow.DROP_OLDEST,
    )
    val events: SharedFlow<CoreEvent> = _events.asSharedFlow()

    override fun onEvent(event: CoreEvent) {
        _events.tryEmit(event)
    }

    companion object {
        const val DEFAULT_BUFFER_CAPACITY = 64
    }
}
