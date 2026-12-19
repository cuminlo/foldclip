package com.foldclip.app.platform

import android.content.Intent
import android.net.Uri
import com.foldclip.app.core.SharePayloadParser
import com.foldclip.app.core.SharedPayload
import com.foldclip.app.core.ShareUnsupportedReason

/** Extracts plain-text or image share data from an [Intent] without throwing on malformed extras. */
object ShareIntentParser {
    fun parse(intent: Intent?): SharedPayload {
        if (intent == null) return SharedPayload.Unsupported(ShareUnsupportedReason.UNSUPPORTED_ACTION)
        val action = try {
            intent.action
        } catch (_: Throwable) {
            null
        }
        val mimeType = safeMimeType(intent)
        val text = safeText(intent)
        val streamUris = safeStreamUris(intent)
        val singleUri = if (action == SharePayloadParser.ACTION_SEND) {
            streamUris.firstOrNull()?.toString()
        } else {
            null
        }
        val multiUris = if (action == SharePayloadParser.ACTION_SEND_MULTIPLE) {
            streamUris.map { it.toString() }
        } else {
            emptyList()
        }
        val clipUris = safeClipDataUris(intent)
        return try {
            SharePayloadParser.parse(
                action = action,
                mimeType = mimeType,
                text = text,
                singleUri = singleUri,
                multiUris = multiUris,
                clipDataUris = clipUris,
            )
        } catch (_: Throwable) {
            SharedPayload.Unsupported(ShareUnsupportedReason.UNSUPPORTED_TYPE)
        }
    }

    private fun safeMimeType(intent: Intent): String? = try {
        intent.type ?: intent.clipData?.description?.let { description ->
            if (description.mimeTypeCount > 0) description.getMimeType(0) else null
        }
    } catch (_: Throwable) {
        null
    }

    private fun safeText(intent: Intent): String? {
        val extraText = try {
            intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString()
        } catch (_: Throwable) {
            null
        }
        if (!extraText.isNullOrBlank()) return extraText
        return try {
            val clip = intent.clipData
            if (clip == null || clip.itemCount <= 0) {
                null
            } else {
                clip.getItemAt(0)?.text?.toString()
            }
        } catch (_: Throwable) {
            null
        }
    }

    @Suppress("DEPRECATION")
    private fun safeStreamUris(intent: Intent): List<Uri> {
        return try {
            val extra: Any? = intent.extras?.get(Intent.EXTRA_STREAM)
            when (extra) {
                is Uri -> listOf(extra)
                is Iterable<*> -> extra.mapNotNull { it as? Uri }
                is Array<*> -> extra.mapNotNull { it as? Uri }
                else -> emptyList()
            }
        } catch (_: Throwable) {
            emptyList()
        }
    }

    private fun safeClipDataUris(intent: Intent): List<String> {
        return try {
            val clip = intent.clipData
            if (clip == null) {
                emptyList()
            } else {
                (0 until clip.itemCount).mapNotNull { index ->
                    clip.getItemAt(index)?.uri?.toString()
                }
            }
        } catch (_: Throwable) {
            emptyList()
        }
    }
}
