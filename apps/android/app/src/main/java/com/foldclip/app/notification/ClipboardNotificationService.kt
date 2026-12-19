package com.foldclip.app.notification

import android.app.Service
import android.content.Intent
import android.os.IBinder
import com.foldclip.app.platform.NotificationPermission

/**
 * Channel 4: foreground service that keeps a persistent notification-bar entry available.
 * Opening the notification launches Foldclip; its action captures through the same trampoline
 * and core pipeline as the Quick Settings tile.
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
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (!NotificationPermission.isGranted(this)) {
            disable(ClipboardNotificationDisabledReason.NotificationPermissionMissing)
            return START_NOT_STICKY
        }
        return START_STICKY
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
