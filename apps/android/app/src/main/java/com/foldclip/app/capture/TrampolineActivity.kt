package com.foldclip.app.capture

import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.view.Gravity
import android.view.WindowManager
import android.widget.Toast
import androidx.activity.ComponentActivity
import com.foldclip.app.R
import com.foldclip.app.platform.AndroidClipboardReader
import com.foldclip.app.platform.ClipboardCapturePipeline
import com.foldclip.app.platform.ClipboardContent
import com.foldclip.app.platform.withCaptureSession
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch

/** App-process coroutine scope owned by no Activity; capture work finishes even after Trampoline closes. */
internal object CaptureWork {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    fun launch(block: suspend () -> Unit): Job = scope.launch { block() }
}

/**
 * Channel 2's 1px transparent focus window. The tile service starts it so the app briefly owns
 * input focus (required to read the clipboard), then it closes immediately (always within 150ms)
 * while the read payload is processed through the shared core session in the process scope.
 */
class TrampolineActivity : ComponentActivity() {
    private val handler = Handler(Looper.getMainLooper())
    private var handled = false
    private val finishFallback = Runnable {
        if (handled) return@Runnable
        handled = true
        Toast.makeText(applicationContext, R.string.capture_focus_unavailable, Toast.LENGTH_SHORT).show()
        finish()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.setLayout(1, 1)
        window.setGravity(Gravity.TOP or Gravity.START)
        window.setDimAmount(0f)
        window.addFlags(WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL)
        handler.postDelayed(finishFallback, FINISH_DEADLINE_MS)
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (!hasFocus || handled) return
        handled = true
        handler.removeCallbacks(finishFallback)

        val appContext = applicationContext
        val content = AndroidClipboardReader.read(appContext)
        if (content !is ClipboardContent.Text && content !is ClipboardContent.Image) {
            showCaptureContentNotice(appContext, content)
            finish()
            return
        }

        CaptureWork.launch {
            handleCaptured(appContext, content)
        }
        finish()
    }

    private suspend fun handleCaptured(context: Context, content: ClipboardContent) {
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

    override fun onDestroy() {
        handler.removeCallbacks(finishFallback)
        super.onDestroy()
    }

    private companion object {
        const val FINISH_DEADLINE_MS = 150L
    }
}

/** Redirects to the trampoline; kept here so the tile service has no activity-lifecycle code. */
internal fun trampolineIntent(context: Context): Intent =
    Intent(context, TrampolineActivity::class.java).addFlags(
        Intent.FLAG_ACTIVITY_NEW_TASK or
            Intent.FLAG_ACTIVITY_NO_ANIMATION or
            Intent.FLAG_ACTIVITY_EXCLUDE_FROM_RECENTS or
            Intent.FLAG_ACTIVITY_NO_USER_ACTION,
    )
