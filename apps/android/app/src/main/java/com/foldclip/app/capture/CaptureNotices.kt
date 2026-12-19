package com.foldclip.app.capture

import android.content.Context
import android.widget.Toast
import com.foldclip.app.R
import com.foldclip.app.platform.CaptureSessionResult
import com.foldclip.app.platform.ClipCopy
import com.foldclip.app.platform.ClipCopyOutcome
import com.foldclip.app.platform.ClipboardCaptureOutcome
import com.foldclip.app.platform.ClipboardContent

/**
 * User-visible notices shared by channels 1 and 2. Sensitive clipboard content is always ignored
 * silently: it produces neither a notice nor a storage write.
 */
internal fun captureContentNoticeRes(content: ClipboardContent): Int? = when (content) {
    ClipboardContent.Empty -> R.string.capture_empty
    ClipboardContent.Sensitive -> null
    ClipboardContent.Unsupported -> R.string.capture_unsupported
    is ClipboardContent.Failed -> R.string.capture_read_failed
    is ClipboardContent.Text,
    is ClipboardContent.Image,
    -> null
}

internal fun captureOutcomeMessageRes(outcome: ClipboardCaptureOutcome): Int? = when (outcome) {
    ClipboardCaptureOutcome.Empty -> R.string.capture_empty
    ClipboardCaptureOutcome.Sensitive -> null
    ClipboardCaptureOutcome.SelfWrite -> R.string.capture_self_write
    ClipboardCaptureOutcome.Duplicate -> R.string.capture_duplicate
    ClipboardCaptureOutcome.UnsupportedContent -> R.string.capture_unsupported
    is ClipboardCaptureOutcome.Written -> if (outcome.image) R.string.capture_saved_image else R.string.capture_saved_text
    is ClipboardCaptureOutcome.SkippedPinned -> R.string.capture_skipped_pinned
    is ClipboardCaptureOutcome.TooLarge -> if (outcome.image) R.string.capture_image_too_large else R.string.capture_text_too_large
    is ClipboardCaptureOutcome.Failed -> null
}

internal fun captureOutcomeMessage(context: Context, outcome: ClipboardCaptureOutcome): String? = when (outcome) {
    is ClipboardCaptureOutcome.TooLarge -> {
        val limitMb = outcome.maxBytes / (1024L * 1024L)
        context.getString(captureOutcomeMessageRes(outcome)!!, limitMb)
    }

    is ClipboardCaptureOutcome.Failed -> context.getString(R.string.capture_failed, outcome.message)

    else -> captureOutcomeMessageRes(outcome)?.let(context::getString)
}

internal fun showCaptureContentNotice(context: Context, content: ClipboardContent) {
    val messageRes = captureContentNoticeRes(content) ?: return
    Toast.makeText(context, messageRes, Toast.LENGTH_SHORT).show()
}

internal fun showCaptureResultNotice(context: Context, result: CaptureSessionResult<ClipboardCaptureOutcome>) {
    when (result) {
        is CaptureSessionResult.Completed -> {
            val message = captureOutcomeMessage(context, result.value) ?: return
            Toast.makeText(context, message, Toast.LENGTH_SHORT).show()
        }

        CaptureSessionResult.PermissionMissing -> Toast.makeText(
            context,
            R.string.capture_permission_missing,
            Toast.LENGTH_SHORT,
        ).show()

        CaptureSessionResult.NotInitialized -> Toast.makeText(
            context,
            R.string.capture_not_initialized,
            Toast.LENGTH_SHORT,
        ).show()

        is CaptureSessionResult.EngineFailed -> Toast.makeText(
            context,
            context.getString(R.string.capture_engine_failed, result.message),
            Toast.LENGTH_SHORT,
        ).show()
    }
}

/** Notification-bar "复制最新": confirms what landed on the clipboard without leaving the current app. */
internal fun showCopyLatestNotice(context: Context, outcome: ClipCopyOutcome) {
    val message = when (outcome) {
        is ClipCopyOutcome.Copied -> if (outcome.image) {
            context.getString(R.string.copy_latest_image_done)
        } else {
            context.getString(R.string.copy_latest_done, ClipCopy.singleLine(outcome.text.orEmpty(), COPY_LATEST_PREVIEW_CHARS))
        }
        ClipCopyOutcome.NoClips -> context.getString(R.string.copy_latest_empty)
        ClipCopyOutcome.Unavailable -> context.getString(R.string.capture_not_initialized)
        is ClipCopyOutcome.Failed -> context.getString(R.string.copy_latest_failed, outcome.message)
    }
    Toast.makeText(context, message, Toast.LENGTH_SHORT).show()
}

private const val COPY_LATEST_PREVIEW_CHARS = 60
