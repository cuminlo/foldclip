package com.foldclip.app.notification

import android.content.Context
import android.content.Intent
import androidx.core.app.NotificationManagerCompat
import com.foldclip.app.data.FoldclipPreferences
import com.foldclip.app.platform.NotificationPermission
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch

/** Starts/stops the persistent notification service and persists auto-disable without blocking UI. */
object ClipboardNotificationController {
    fun start(context: Context): Boolean {
        val app = context.applicationContext
        return try {
            app.startForegroundService(Intent(app, ClipboardNotificationService::class.java))
            true
        } catch (_: Throwable) {
            ClipboardNotificationStatus.markDisabled(ClipboardNotificationDisabledReason.ServiceStartFailed)
            persistDisabled(app)
            false
        }
    }

    fun stop(context: Context) {
        val app = context.applicationContext
        try {
            app.stopService(Intent(app, ClipboardNotificationService::class.java))
        } catch (_: Throwable) {
            // Service is already gone; status is owned by the caller.
        }
    }

    /** Rewrites the running entry's text with the latest clip; a no-op while the entry is off. */
    fun showPreview(context: Context, preview: String?) {
        val app = context.applicationContext
        if (!ClipboardNotificationService.isRunning || !NotificationPermission.isGranted(app)) return
        try {
            val notification = ClipboardNotificationFactory(app).build(preview)
            NotificationManagerCompat.from(app).notify(ClipboardNotificationService.NOTIFICATION_ID, notification)
        } catch (_: Throwable) {
            // The entry keeps its previous text; the next history refresh tries again.
        }
    }

    internal fun persistDisabled(context: Context) {
        val app = context.applicationContext
        ClipboardNotificationPersistence.scope.launch {
            runCatching { FoldclipPreferences(app).setNotificationBarEnabled(false) }
        }
    }
}

/** App-wide IO scope so an auto-disable write survives the service's own teardown. */
internal object ClipboardNotificationPersistence {
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
}
