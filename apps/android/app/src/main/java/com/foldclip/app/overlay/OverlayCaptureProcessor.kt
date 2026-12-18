package com.foldclip.app.overlay

import android.content.Context
import android.widget.Toast
import com.foldclip.app.R
import com.foldclip.app.capture.showCaptureContentNotice
import com.foldclip.app.capture.showCaptureResultNotice
import com.foldclip.app.platform.ClipboardCapturePipeline
import com.foldclip.app.platform.ClipboardContent
import com.foldclip.app.platform.withCaptureSession
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

/** Runs the shared channel-2 capture pipeline for overlay bubble content. */
internal class OverlayCaptureProcessor(
    private val context: Context,
    private val scope: CoroutineScope,
    private val isActive: () -> Boolean,
) {
    fun process(content: ClipboardContent) {
        if (!isActive()) return
        if (content !is ClipboardContent.Text && content !is ClipboardContent.Image) {
            showCaptureContentNotice(context, content)
            return
        }
        scope.launch {
            try {
                val result = withCaptureSession(context) { repository ->
                    ClipboardCapturePipeline.captureClipboardContent(context, content, repository)
                }
                showCaptureResultNotice(context, result)
            } catch (e: CancellationException) {
                throw e
            } catch (_: Throwable) {
                Toast.makeText(context, R.string.capture_engine_failed_generic, Toast.LENGTH_SHORT).show()
            }
        }
    }
}
