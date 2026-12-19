package com.foldclip.app.core

/** Outcome of a core call made through [CoreEngineRunner]: no open session, a described failure, or a value. */
sealed interface CoreResult<out T> {
    data class Ok<T>(val value: T) : CoreResult<T>
    data class Failed(val message: String) : CoreResult<Nothing>
    data object Unavailable : CoreResult<Nothing>
}

inline fun <T, R> CoreResult<T>.map(transform: (T) -> R): CoreResult<R> = when (this) {
    is CoreResult.Ok -> CoreResult.Ok(transform(value))
    is CoreResult.Failed -> CoreResult.Failed(message)
    CoreResult.Unavailable -> CoreResult.Unavailable
}
