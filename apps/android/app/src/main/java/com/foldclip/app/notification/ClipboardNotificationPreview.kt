package com.foldclip.app.notification

import com.foldclip.app.platform.ClipCopy
import uniffi.foldclip_ffi.ClipKind
import uniffi.foldclip_ffi.ClipSummary

/**
 * How the notification-bar entry summarizes the clip that [ClipCopy.latestClip] picks, so the
 * entry's text and its "copy latest" action can never disagree about which clip is "latest".
 */
internal object ClipboardNotificationPreview {
    const val MAX_CHARS = 120

    /** Single line; text clips never render blank, images get [imageLabel]. */
    fun of(clip: ClipSummary?, imageLabel: String): String? {
        if (clip == null) return null
        return if (clip.kind == ClipKind.IMAGE) {
            imageLabel
        } else {
            ClipCopy.singleLine(clip.previewText, MAX_CHARS).ifEmpty { null }
        }
    }
}
