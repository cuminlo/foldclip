package com.foldclip.app.core

import java.util.Locale

/** Optional Shizuku background clipboard listener states; the feature is off by default. */
enum class ShizukuStatus {
    DISABLED,
    NOT_INSTALLED,
    SERVICE_NOT_RUNNING,
    PERMISSION_NOT_GRANTED,
    READY,
    API_DEGRADED,
}

/** Pure runtime view of Shizuku availability, permission, listening, and diagnostic degradation. */
data class ShizukuRuntimeState(
    val enabled: Boolean = false,
    val installed: Boolean = false,
    val binderRunning: Boolean = false,
    val permissionGranted: Boolean = false,
    val degradedReason: String? = null,
    val listening: Boolean = false,
) {
    val status: ShizukuStatus
        get() = when {
            !enabled -> ShizukuStatus.DISABLED
            !installed -> ShizukuStatus.NOT_INSTALLED
            !binderRunning -> ShizukuStatus.SERVICE_NOT_RUNNING
            degradedReason != null -> ShizukuStatus.API_DEGRADED
            !permissionGranted -> ShizukuStatus.PERMISSION_NOT_GRANTED
            else -> ShizukuStatus.READY
        }
}

sealed interface ShizukuStateEvent {
    data class EnabledChanged(val enabled: Boolean) : ShizukuStateEvent
    data class BinderStateChanged(val installed: Boolean, val binderRunning: Boolean) : ShizukuStateEvent
    data class PermissionChanged(val granted: Boolean) : ShizukuStateEvent
    data class Degraded(val reason: String?) : ShizukuStateEvent
    data class ListeningChanged(val listening: Boolean) : ShizukuStateEvent
}

/** Deterministic state transitions for the optional Shizuku listener. */
object ShizukuStateReducer {
    fun reduce(state: ShizukuRuntimeState, event: ShizukuStateEvent): ShizukuRuntimeState = when (event) {
        is ShizukuStateEvent.EnabledChanged -> when {
            !event.enabled -> state.copy(enabled = false, listening = false)
            !state.enabled -> state.copy(enabled = true, listening = false, degradedReason = null)
            else -> state.copy(enabled = true)
        }

        is ShizukuStateEvent.BinderStateChanged -> {
            val wasRunning = state.installed && state.binderRunning
            val isRunning = event.installed && event.binderRunning
            state.copy(
                installed = event.installed,
                binderRunning = event.binderRunning,
                listening = if (isRunning) state.listening else false,
                degradedReason = if (!wasRunning && isRunning) null else state.degradedReason,
            )
        }

        is ShizukuStateEvent.PermissionChanged -> {
            val recovered = !state.permissionGranted && event.granted
            state.copy(
                permissionGranted = event.granted,
                listening = if (event.granted) state.listening else false,
                degradedReason = if (recovered || !event.granted) null else state.degradedReason,
            )
        }

        is ShizukuStateEvent.Degraded -> {
            val reason = event.reason?.trim()?.takeIf { it.isNotEmpty() }
            state.copy(
                degradedReason = reason,
                listening = if (reason != null) false else state.listening,
            )
        }

        is ShizukuStateEvent.ListeningChanged -> {
            val ready = state.enabled && state.installed && state.binderRunning &&
                state.permissionGranted && state.degradedReason == null
            state.copy(listening = event.listening && ready)
        }
    }
}

/** Local-only package blacklist persisted as newline-separated package names in DataStore. */
object ShizukuClipboardBlacklist {
    private val PACKAGE_NAME = Regex("[a-zA-Z][a-zA-Z0-9_]*(\\.[a-zA-Z][a-zA-Z0-9_]*)+")

    fun normalize(raw: String?): String? {
        val value = raw?.trim().orEmpty()
        if (value.isEmpty() || !PACKAGE_NAME.matches(value)) return null
        return value.lowercase(Locale.ROOT)
    }

    fun parse(stored: String?): Set<String> {
        if (stored.isNullOrBlank()) return emptySet()
        return stored.lineSequence().mapNotNull(::normalize).toCollection(LinkedHashSet())
    }

    fun serialize(packages: Collection<String>): String =
        packages.mapNotNull(::normalize).distinct().sorted().joinToString("\n")

    fun contains(packages: Set<String>, sourcePackage: String?): Boolean {
        val source = normalize(sourcePackage) ?: return false
        return packages.any { normalize(it) == source }
    }
}

/** Clipboard change payload sent from Shizuku's UserService, with no storage logic attached. */
data class ShizukuClipboardEvent(
    val sourcePackage: String? = null,
    val sensitive: Boolean = false,
    val text: String? = null,
    val imageUri: String? = null,
    val imageMimeType: String? = null,
)

sealed interface ShizukuFilterDecision {
    data object SkipSensitive : ShizukuFilterDecision
    data object SkipSelfWrite : ShizukuFilterDecision
    data object SkipBlacklisted : ShizukuFilterDecision
    data object SkipEmpty : ShizukuFilterDecision
    data object SkipUnsupported : ShizukuFilterDecision
    data class CaptureText(val text: String) : ShizukuFilterDecision
    data class CaptureImage(val uri: String, val mimeType: String?) : ShizukuFilterDecision
}

/** Strict filter order: EXTRA_IS_SENSITIVE, self-write fingerprint window, local package blacklist. */
object ShizukuClipboardFilter {
    fun evaluate(
        event: ShizukuClipboardEvent,
        blacklist: Set<String>,
        isSelfWrite: (String) -> Boolean,
    ): ShizukuFilterDecision {
        if (event.sensitive) return ShizukuFilterDecision.SkipSensitive

        val text = event.text?.takeIf { it.isNotBlank() }
        val rawImageUri = event.imageUri?.takeIf { it.isNotEmpty() }
        val imageMimeType = event.imageMimeType?.trim()?.lowercase(Locale.ROOT)?.takeIf { it.isNotEmpty() }
        val imageUri = if (text == null) {
            rawImageUri?.takeIf { uri ->
                ContentUriPolicy.isSupported(uri) && (imageMimeType == null || imageMimeType.startsWith("image/"))
            }
        } else {
            null
        }

        if (text != null && isSelfWrite(ClipboardFingerprint.text(text))) {
            return ShizukuFilterDecision.SkipSelfWrite
        }
        if (imageUri != null && isSelfWrite(ClipboardFingerprint.imageUri(imageUri))) {
            return ShizukuFilterDecision.SkipSelfWrite
        }
        if (ShizukuClipboardBlacklist.contains(blacklist, event.sourcePackage)) {
            return ShizukuFilterDecision.SkipBlacklisted
        }

        if (text != null) return ShizukuFilterDecision.CaptureText(text)
        if (imageUri != null) return ShizukuFilterDecision.CaptureImage(imageUri, imageMimeType)
        if (rawImageUri != null || event.imageMimeType != null) return ShizukuFilterDecision.SkipUnsupported
        return ShizukuFilterDecision.SkipEmpty
    }
}
