package com.foldclip.app.notification

import android.app.Service
import android.content.Intent
import android.os.IBinder
import com.foldclip.app.R
import com.foldclip.app.core.CoreResult
import com.foldclip.app.notification.ClipboardNotificationPersistence.scope
import com.foldclip.app.platform.CaptureSessionResult
import com.foldclip.app.platform.ClipCopy
import com.foldclip.app.platform.NotificationPermission
import com.foldclip.app.platform.withCaptureSession
import kotlinx.coroutines.launch

/**
 * Channel 4: foreground service that keeps a persistent notification-bar entry available.
 * Opening the notification launches Foldclip; its "copy latest" action puts the newest clip on
 * the clipboard without leaving the current app, "capture" goes through the same trampoline and
 * core pipeline as the Quick Settings tile. The entry's text tracks the latest clip while the
 * app process refreshes history (ViewModel) and is reloaded once whenever the service starts.
 */
class ClipboardNotificationService : Service() {
    private lateinit var notificationFactory: ClipboardNotificationFactory

    override fun onCreate() {
        super.onCreate()
        notificationFactory = ClipboardNotificationFactory(this)
        notificationFactory.createChannel()
        if (!NotificationPermission.isGranted(this)) {
            disable(ClipboardNotificationDisabledReason.NotificationPermissionMissing)
            return
        }
        try {
            startForeground(NOTIFICATION_ID, notificationFactory.build())
        } catch (_: Throwable) {
            disable(ClipboardNotificationDisabledReason.ServiceStartFailed)
            return
        }
        isRunning = true
        ClipboardNotificationStatus.markRunning()
        refreshPreview()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (!NotificationPermission.isGranted(this)) {
            disable(ClipboardNotificationDisabledReason.NotificationPermissionMissing)
            return START_NOT_STICKY
        }
        return START_STICKY
    }

    private fun refreshPreview() {
        scope.launch {
            val overview = when (val session = withCaptureSession(applicationContext) { it.historyOverview() }) {
                is CaptureSessionResult.Completed -> (session.value as? CoreResult.Ok)?.value
                else -> null
            }
            val preview = ClipboardNotificationPreview.of(
                overview?.let(ClipCopy::latestClip),
                getString(R.string.notification_bar_image_preview),
            )
            ClipboardNotificationController.showPreview(this@ClipboardNotificationService, preview)
        }
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onDestroy() {
        isRunning = false
        if (ClipboardNotificationStatus.state.value is ClipboardNotificationState.Running) {
            ClipboardNotificationStatus.markStopped()
        }
        stopForeground(STOP_FOREGROUND_REMOVE)
        super.onDestroy()
    }

    private fun disable(reason: ClipboardNotificationDisabledReason) {
        ClipboardNotificationStatus.markDisabled(reason)
        ClipboardNotificationController.persistDisabled(this)
        stopSelf()
    }

    companion object {
        const val NOTIFICATION_ID = 0x4643

        @Volatile
        var isRunning: Boolean = false
            private set
    }
}
