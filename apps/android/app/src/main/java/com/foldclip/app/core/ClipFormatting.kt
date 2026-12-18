package com.foldclip.app.core

import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale

/** Pure text shaping for clip rows and previews; no Android dependencies so it stays unit-testable. */
object ClipFormatting {
    private const val KILO = 1024.0
    private val UNITS = arrayOf("B", "KB", "MB", "GB")

    fun byteLabel(bytes: ULong): String {
        val value = bytes.toLong().coerceAtLeast(0)
        var scaled = value.toDouble()
        var unit = 0
        while (scaled >= KILO && unit < UNITS.lastIndex) {
            scaled /= KILO
            unit++
        }
        return if (unit == 0) "$value B" else String.format(Locale.US, "%.1f %s", scaled, UNITS[unit])
    }

    /** `HH:mm` for today, `MM-dd HH:mm` for this year, `yyyy-MM-dd` otherwise. */
    fun timeLabel(epochMs: Long, zone: ZoneId = ZoneId.systemDefault()): String {
        val time = Instant.ofEpochMilli(epochMs).atZone(zone)
        val now = Instant.now().atZone(zone)
        return when {
            time.toLocalDate() == now.toLocalDate() -> time.format(DateTimeFormatter.ofPattern("HH:mm"))
            time.year == now.year -> time.format(DateTimeFormatter.ofPattern("MM-dd HH:mm"))
            else -> time.format(DateTimeFormatter.ofPattern("yyyy-MM-dd"))
        }
    }

    /** Caps how much text reaches the UI; returns the visible slice and whether anything was cut. */
    fun truncate(text: String, limit: Int): TruncatedText {
        require(limit > 0) { "limit must be positive" }
        val clipped = text.length > limit
        return TruncatedText(if (clipped) text.take(limit) else text, clipped, text.length)
    }

    /** Single-line label used for the first line of a list row. */
    fun firstLine(text: String, maxChars: Int = 80): String {
        val line = text.lineSequence().firstOrNull { it.isNotBlank() } ?: ""
        return truncate(line, maxChars).text
    }
}

data class TruncatedText(val text: String, val truncated: Boolean, val fullLength: Int)
