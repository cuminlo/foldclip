package com.foldclip.app.notification

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import androidx.core.app.NotificationCompat
import com.foldclip.app.MainActivity
import com.foldclip.app.R
import com.foldclip.app.capture.trampolineIntent

/** Persistent notification-bar entry for opening Foldclip or capturing the current clipboard. */
internal class ClipboardNotificationFactory(private val context: Context) {
    fun createChannel() {
        val manager = context.getSystemService(NotificationManager::class.java) ?: return
        val channel = NotificationChannel(
            CHANNEL_ID,
            context.getString(R.string.notification_bar_channel),
            NotificationManager.IMPORTANCE_LOW,
        ).apply {
            description = context.getString(R.string.notification_bar_text)
            setShowBadge(false)
        }
        manager.createNotificationChannel(channel)
    }

    fun build(): Notification {
        val openApp = PendingIntent.getActivity(
            context,
            REQUEST_OPEN_APP,
            Intent(context, MainActivity::class.java).addFlags(
                Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP,
            ),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val capture = PendingIntent.getActivity(
            context,
            REQUEST_CAPTURE,
            trampolineIntent(context),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        return NotificationCompat.Builder(context, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_foldclip_mark)
            .setContentTitle(context.getString(R.string.notification_bar_title))
            .setContentText(context.getString(R.string.notification_bar_text))
            .setContentIntent(openApp)
            .addAction(
                R.drawable.ic_tile_capture,
                context.getString(R.string.notification_bar_action_capture),
                capture,
            )
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setSilent(true)
            .setPriority(NotificationCompat.PRIORITY_LOW)
            .setCategory(NotificationCompat.CATEGORY_SERVICE)
            .build()
    }

    private companion object {
        const val CHANNEL_ID = "foldclip_notification_bar"
        const val REQUEST_OPEN_APP = 0
        const val REQUEST_CAPTURE = 1
    }
}
