package com.foldclip.app.notification

import android.content.Context
import android.content.Intent
import com.foldclip.app.data.FoldclipPreferences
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
