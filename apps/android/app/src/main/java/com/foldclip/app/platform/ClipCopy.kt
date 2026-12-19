package com.foldclip.app.platform

import android.content.Context
import com.foldclip.app.core.CoreResult
import com.foldclip.app.core.FoldclipRepository
import uniffi.foldclip_ffi.ClipKind
import uniffi.foldclip_ffi.ClipSummary
import uniffi.foldclip_ffi.HistoryOverview

/** Result of putting one clip on the clipboard through the shared core session. */
internal sealed interface ClipCopyOutcome {
    data class Copied(val image: Boolean, val text: String?) : ClipCopyOutcome
    data class Failed(val message: String) : ClipCopyOutcome
    data object NoClips : ClipCopyOutcome
    data object Unavailable : ClipCopyOutcome
}

/** The single clipboard-write path shared by the history list and the notification-bar "copy latest" action. */
internal object ClipCopy {
    suspend fun text(context: Context, repository: FoldclipRepository, relativePath: String, moveToTop: Boolean): ClipCopyOutcome {
        return when (val result = repository.textForCopy(relativePath, moveToTop)) {
            is CoreResult.Ok -> {
                ClipboardWriter.copyText(context, result.value.text)
                ClipCopyOutcome.Copied(image = false, text = result.value.text)
            }
            is CoreResult.Failed -> ClipCopyOutcome.Failed(result.message)
            CoreResult.Unavailable -> ClipCopyOutcome.Unavailable
        }
    }

    suspend fun image(
        context: Context,
        shareFiles: ShareFiles,
        repository: FoldclipRepository,
        relativePath: String,
        moveToTop: Boolean,
    ): ClipCopyOutcome {
        return when (val result = repository.imageForCopy(relativePath, moveToTop)) {
            is CoreResult.Ok -> {
                val shared = runCatching { shareFiles.writeImage(result.value.second, result.value.first) }
                if (shared.isSuccess) {
                    ClipboardWriter.copyImage(context, shared.getOrThrow().uri, result.value.first)
                    ClipCopyOutcome.Copied(image = true, text = null)
                } else {
                    ClipCopyOutcome.Failed(shared.exceptionOrNull()?.message ?: "未知错误")
                }
            }
            is CoreResult.Failed -> ClipCopyOutcome.Failed(result.message)
            CoreResult.Unavailable -> ClipCopyOutcome.Unavailable
        }
    }

    /** The newest visible history clip, or the newest pinned one when history is empty. */
    fun latestClip(overview: HistoryOverview): ClipSummary? =
        overview.visibleHistory.firstOrNull() ?: overview.pinned.firstOrNull()

    /** Newest clip; `moveToTopOnPaste` follows the Sync Folder config. */
    suspend fun latest(context: Context, shareFiles: ShareFiles, repository: FoldclipRepository): ClipCopyOutcome {
        val moveToTop = when (val config = repository.config()) {
            is CoreResult.Ok -> config.value.config?.history?.moveToTopOnPaste ?: true
            else -> true
        }
        return when (val overview = repository.historyOverview()) {
            is CoreResult.Ok -> {
                when (val clip = latestClip(overview.value)) {
                    null -> ClipCopyOutcome.NoClips
                    else -> if (clip.kind == ClipKind.IMAGE) {
                        image(context, shareFiles, repository, clip.relativePath, moveToTop)
                    } else {
                        text(context, repository, clip.relativePath, moveToTop)
                    }
                }
            }
            is CoreResult.Failed -> ClipCopyOutcome.Failed(overview.message)
            CoreResult.Unavailable -> ClipCopyOutcome.Unavailable
        }
    }

    /** One line for toasts and the notification entry. */
    fun singleLine(text: String, maxChars: Int): String =
        text.replace("\r", "").replace('\n', ' ').trim().take(maxChars)
}
