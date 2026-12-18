package com.foldclip.app.core

/** Text prepared for on-screen preview. The clipboard always receives the full original. */
data class PreviewText(val text: String, val truncated: Boolean)

/**
 * UTF-8-safe truncation for previews: never splits a multi-byte character or a surrogate pair,
 * so a huge clip can be rendered without loading the whole payload into the text stack.
 */
object TextPreview {
    const val DEFAULT_MAX_BYTES: Int = 64 * 1024

    fun truncate(text: String, maxBytes: Int = DEFAULT_MAX_BYTES): PreviewText {
        require(maxBytes >= 0) { "maxBytes must be non-negative" }
        if (text.length * 3 <= maxBytes) return PreviewText(text, truncated = false)

        var bytes = 0
        var index = 0
        while (index < text.length) {
            val c = text[index]
            val charBytes: Int
            var step = 1
            when {
                c.code < 0x80 -> charBytes = 1
                c.code < 0x800 -> charBytes = 2
                Character.isHighSurrogate(c) && index + 1 < text.length && Character.isLowSurrogate(text[index + 1]) -> {
                    charBytes = 4
                    step = 2
                }
                else -> charBytes = 3
            }
            if (bytes + charBytes > maxBytes) break
            bytes += charBytes
            index += step
        }
        return PreviewText(text.substring(0, index), truncated = index < text.length)
    }
}
