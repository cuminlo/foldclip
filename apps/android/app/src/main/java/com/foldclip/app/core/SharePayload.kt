package com.foldclip.app.core

data class SharedImage(val uri: String, val mimeType: String?)

enum class ShareUnsupportedReason {
    NO_TEXT,
    NO_IMAGE,
    INVALID_URI,
    UNSUPPORTED_TYPE,
    UNSUPPORTED_ACTION,
}

/** Normalized payload from a share intent, independent of Android framework extras. */
sealed interface SharedPayload {
    data class Text(val text: String) : SharedPayload
    data class Images(val images: List<SharedImage>) : SharedPayload
    data class Unsupported(val reason: ShareUnsupportedReason) : SharedPayload
}

object SharePayloadParser {
    const val ACTION_SEND = "android.intent.action.SEND"
    const val ACTION_SEND_MULTIPLE = "android.intent.action.SEND_MULTIPLE"

    fun parse(
        action: String?,
        mimeType: String?,
        text: String?,
        singleUri: String?,
        multiUris: List<String> = emptyList(),
        clipDataUris: List<String> = emptyList(),
    ): SharedPayload {
        val normalizedType = baseMime(mimeType)
        return when (action?.trim()) {
            ACTION_SEND -> parseSingle(normalizedType, text, singleUri, clipDataUris)
            ACTION_SEND_MULTIPLE -> parseMultiple(normalizedType, singleUri, multiUris, clipDataUris)
            else -> SharedPayload.Unsupported(ShareUnsupportedReason.UNSUPPORTED_ACTION)
        }
    }

    private fun parseSingle(
        type: String,
        text: String?,
        singleUri: String?,
        clipDataUris: List<String>,
    ): SharedPayload = when {
        type == "text/plain" -> {
            if (text.isNullOrBlank()) SharedPayload.Unsupported(ShareUnsupportedReason.NO_TEXT)
            else SharedPayload.Text(text)
        }

        type.startsWith("image/") -> {
            val candidates = buildList {
                singleUri?.let(::add)
                addAll(clipDataUris)
            }
            parseImages(candidates, type)
        }

        else -> SharedPayload.Unsupported(ShareUnsupportedReason.UNSUPPORTED_TYPE)
    }

    private fun parseMultiple(
        type: String,
        singleUri: String?,
        multiUris: List<String>,
        clipDataUris: List<String>,
    ): SharedPayload {
        if (!type.startsWith("image/")) {
            return SharedPayload.Unsupported(ShareUnsupportedReason.UNSUPPORTED_TYPE)
        }
        val candidates = buildList {
            addAll(multiUris)
            singleUri?.let(::add)
            addAll(clipDataUris)
        }
        return parseImages(candidates, type)
    }

    private fun parseImages(rawUris: List<String>, declaredType: String): SharedPayload {
        if (rawUris.isEmpty()) return SharedPayload.Unsupported(ShareUnsupportedReason.NO_IMAGE)
        if (rawUris.any { !ContentUriPolicy.isSupported(it) }) {
            return SharedPayload.Unsupported(ShareUnsupportedReason.INVALID_URI)
        }
        val declaredMime = declaredType.takeIf {
            it.startsWith("image/") && it.length > "image/".length && !it.contains('*')
        }
        val images = rawUris.distinct().map { SharedImage(it, declaredMime) }
        return SharedPayload.Images(images)
    }

    private fun baseMime(mimeType: String?): String =
        mimeType?.substringBefore(';')?.trim()?.lowercase().orEmpty()
}
