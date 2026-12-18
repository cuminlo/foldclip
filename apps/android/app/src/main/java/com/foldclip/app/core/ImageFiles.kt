package com.foldclip.app.core

/** Pure helpers for image clip paths; the bytes themselves only ever travel through the core. */
object ImageFiles {
    private val MIME_BY_EXTENSION = mapOf(
        "png" to "image/png",
        "jpg" to "image/jpeg",
        "jpeg" to "image/jpeg",
        "webp" to "image/webp",
        "gif" to "image/gif",
    )

    val SUPPORTED_EXTENSIONS: Set<String> = MIME_BY_EXTENSION.keys

    fun mimeFor(relativePath: String): String {
        val ext = relativePath.substringAfterLast('.', "").lowercase()
        return MIME_BY_EXTENSION[ext] ?: "image/*"
    }

    fun fileName(relativePath: String): String = relativePath.substringAfterLast('/')
}
