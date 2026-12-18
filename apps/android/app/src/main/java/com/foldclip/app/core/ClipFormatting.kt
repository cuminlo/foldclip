package com.foldclip.app.core

/** Pure text shaping for clip rows and previews; no Android dependencies so it stays unit-testable. */
object ClipFormatting {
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
