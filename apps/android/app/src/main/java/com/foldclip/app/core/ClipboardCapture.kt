package com.foldclip.app.core

import java.io.ByteArrayOutputStream
import java.io.InputStream
import java.security.MessageDigest

/** Stable fingerprints for clipboard payloads; only hashes are kept in memory. */
object ClipboardFingerprint {
    fun text(text: String): String = digest("text:", text.toByteArray(Charsets.UTF_8))

    fun image(bytes: ByteArray): String = digest("image:", bytes)

    fun imageUri(uri: String): String = digest("uri:", uri.toByteArray(Charsets.UTF_8))

    private fun digest(prefix: String, bytes: ByteArray): String {
        val sha = MessageDigest.getInstance("SHA-256")
        sha.update(prefix.toByteArray(Charsets.UTF_8))
        sha.update(bytes)
        return sha.digest().toHex()
    }

    private fun ByteArray.toHex(): String {
        val chars = CharArray(size * 2)
        for (index in indices) {
            val value = this[index].toInt() and 0xFF
            chars[index * 2] = HEX[value ushr 4]
            chars[index * 2 + 1] = HEX[value and 0x0F]
        }
        return String(chars)
    }

    private const val HEX = "0123456789abcdef"
}

/**
 * Remembers fingerprints Foldclip itself just put on the system clipboard. Entries expire after
 * [ttlMs] so an intentional re-copy of the same text/image from another app can be captured again.
 */
class SelfWriteFingerprintWindow(
    private val ttlMs: Long = DEFAULT_TTL_MS,
    private val nowMs: () -> Long = { System.nanoTime() / 1_000_000L },
) {
    private val recordedAt = LinkedHashMap<String, Long>()

    @Synchronized
    fun record(vararg fingerprints: String) {
        record(fingerprints.asList())
    }

    @Synchronized
    fun record(fingerprints: Collection<String>) {
        val now = nowMs()
        prune(now)
        for (fingerprint in fingerprints) {
            if (fingerprint.isNotEmpty()) recordedAt[fingerprint] = now
        }
    }

    @Synchronized
    fun contains(fingerprint: String): Boolean {
        if (fingerprint.isEmpty()) return false
        val now = nowMs()
        prune(now)
        val at = recordedAt[fingerprint] ?: return false
        return now - at <= ttlMs
    }

    @Synchronized
    fun remove(fingerprint: String) {
        recordedAt.remove(fingerprint)
    }

    @Synchronized
    fun clear() {
        recordedAt.clear()
    }

    private fun prune(now: Long) {
        val iterator = recordedAt.entries.iterator()
        while (iterator.hasNext()) {
            val entry = iterator.next()
            if (now - entry.value > ttlMs) iterator.remove()
        }
    }

    companion object {
        const val DEFAULT_TTL_MS = 3_000L
    }
}

enum class CaptureClaim {
    NEW,
    SELF_WRITE,
    DUPLICATE,
}

/**
 * Shared guard for all capture channels: suppresses recapture of Foldclip's own clipboard writes
 * and of an unchanged clipboard payload already handled by any channel.
 */
class ClipboardCaptureGuard(
    private val selfWrites: SelfWriteFingerprintWindow = SelfWriteFingerprintWindow(),
    handledTtlMs: Long = DEFAULT_HANDLED_TTL_MS,
    nowMs: () -> Long = { System.nanoTime() / 1_000_000L },
) {
    private val handled = SelfWriteFingerprintWindow(handledTtlMs, nowMs)

    /** Marks fingerprints Foldclip just wrote to the clipboard for the short self-write window. */
    @Synchronized
    fun recordSelfWrite(vararg fingerprints: String) {
        val valid = fingerprints.filter { it.isNotBlank() }
        if (valid.isEmpty()) return
        selfWrites.record(valid)
    }

    @Synchronized
    fun isSelfWrite(fingerprint: String): Boolean = selfWrites.contains(fingerprint)

    @Synchronized
    fun claim(fingerprint: String): CaptureClaim {
        if (selfWrites.contains(fingerprint)) return CaptureClaim.SELF_WRITE
        if (handled.contains(fingerprint)) return CaptureClaim.DUPLICATE
        handled.record(fingerprint)
        return CaptureClaim.NEW
    }

    /** Allows a retry after a read/write failure so the same clipboard is handled on next focus. */
    @Synchronized
    fun release(fingerprint: String) {
        handled.remove(fingerprint)
    }

    companion object {
        const val DEFAULT_HANDLED_TTL_MS = 1_500L
    }
}

/** Process-wide guard shared by Foldclip's clipboard writer and every capture channel. */
object ClipboardCaptureRegistry {
    val guard: ClipboardCaptureGuard = ClipboardCaptureGuard()
}

object ContentUriPolicy {
    private const val SCHEME = "content://"

    /** Only `content://` streams with a non-empty authority are accepted from clipboard/share intents. */
    fun isSupported(raw: String?): Boolean {
        val value = raw ?: return false
        if (value.isEmpty() || value != value.trim()) return false
        if (!value.startsWith(SCHEME)) return false
        if (value.any { it.isWhitespace() || it.isISOControl() }) return false
        val rest = value.substring(SCHEME.length)
        if (rest.isEmpty() || rest.startsWith('/') || rest.startsWith('?') || rest.startsWith('#')) return false
        val authority = rest.substringBefore('/').substringBefore('?').substringBefore('#')
        return authority.isNotEmpty() && !authority.startsWith(':')
    }
}

data class ClipboardItem(
    val text: String? = null,
    val uri: String? = null,
    val mimeType: String? = null,
)

data class ClipboardSnapshot(
    val sensitiveFlag: Boolean? = null,
    val items: List<ClipboardItem> = emptyList(),
)

sealed interface ClipboardSelection {
    data object Empty : ClipboardSelection
    data object Sensitive : ClipboardSelection
    data class Text(val text: String) : ClipboardSelection
    data class Image(val uri: String, val mimeType: String?) : ClipboardSelection
    data object Unsupported : ClipboardSelection
}

/** Pure clipboard selection rules: sensitive drop on API 33+, then prefer non-empty text over a valid image item. */
object ClipboardCapturePolicy {
    const val SENSITIVE_API_LEVEL = 33

    fun select(snapshot: ClipboardSnapshot, apiLevel: Int): ClipboardSelection {
        if (apiLevel >= SENSITIVE_API_LEVEL && snapshot.sensitiveFlag == true) {
            return ClipboardSelection.Sensitive
        }
        var textSelection: ClipboardSelection.Text? = null
        var imageSelection: ClipboardSelection.Image? = null
        var sawImageUri = false
        for (item in snapshot.items) {
            val text = item.text
            if (textSelection == null && !text.isNullOrBlank()) {
                textSelection = ClipboardSelection.Text(text)
            }
            val uri = item.uri ?: continue
            val mime = item.mimeType?.trim()?.lowercase()?.takeIf { it.isNotEmpty() }
            val imageLike = mime == null || mime.startsWith("image/")
            if (!imageLike) continue
            sawImageUri = true
            if (imageSelection == null && ContentUriPolicy.isSupported(uri)) {
                imageSelection = ClipboardSelection.Image(uri, mime)
            }
        }
        if (textSelection != null) return textSelection
        if (imageSelection != null) return imageSelection
        return if (sawImageUri) ClipboardSelection.Unsupported else ClipboardSelection.Empty
    }
}

object ClipboardLimits {
    const val DEFAULT_MAX_MB = 10u
    const val BYTES_PER_MB = 1024L * 1024L

    fun bytesForMegabytes(megabytes: UInt): Long = megabytes.toLong() * BYTES_PER_MB

    fun utf8Length(text: String): Long = text.toByteArray(Charsets.UTF_8).size.toLong()

    fun fitsText(text: String, maxBytes: Long): Boolean = utf8Length(text) <= maxBytes
}

data class CaptureLimits(
    val maxTextBytes: Long = ClipboardLimits.bytesForMegabytes(ClipboardLimits.DEFAULT_MAX_MB),
    val maxImageBytes: Long = ClipboardLimits.bytesForMegabytes(ClipboardLimits.DEFAULT_MAX_MB),
) {
    companion object {
        val DEFAULT = CaptureLimits()

        fun fromMegabytes(maxTextMb: UInt, maxImageMb: UInt): CaptureLimits = CaptureLimits(
            maxTextBytes = ClipboardLimits.bytesForMegabytes(maxTextMb),
            maxImageBytes = ClipboardLimits.bytesForMegabytes(maxImageMb),
        )
    }
}

sealed interface BoundedReadResult {
    data class Ok(val bytes: ByteArray) : BoundedReadResult
    data class TooLarge(val maxBytes: Long) : BoundedReadResult
    data class Failed(val message: String) : BoundedReadResult
}

/** Reads a stream into memory only up to [maxBytes], never buffering an oversized payload. */
object BoundedRead {
    fun read(input: InputStream, maxBytes: Long): BoundedReadResult {
        if (maxBytes < 0L) return BoundedReadResult.TooLarge(maxBytes)
        return try {
            val out = ByteArrayOutputStream()
            val buffer = ByteArray(8 * 1024)
            var total = 0L
            while (true) {
                val count = input.read(buffer)
                if (count < 0) break
                if (count == 0) {
                    val single = input.read()
                    if (single < 0) break
                    total += 1L
                    if (total > maxBytes) return BoundedReadResult.TooLarge(maxBytes)
                    out.write(single)
                    continue
                }
                total += count.toLong()
                if (total > maxBytes) return BoundedReadResult.TooLarge(maxBytes)
                out.write(buffer, 0, count)
            }
            BoundedReadResult.Ok(out.toByteArray())
        } catch (e: Exception) {
            BoundedReadResult.Failed(e.message?.takeIf { it.isNotBlank() } ?: "读取失败")
        }
    }
}
