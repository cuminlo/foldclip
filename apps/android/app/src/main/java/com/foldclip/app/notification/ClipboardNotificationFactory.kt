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
import com.foldclip.app.capture.TrampolineActivity
import com.foldclip.app.capture.trampolineIntent

/**
 * Persistent notification-bar entry: shows the latest clip, copies it without leaving the current
 * app, opens Foldclip, or captures the current clipboard.
 */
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

    fun build(preview: String? = null): Notification {
        val openApp = PendingIntent.getActivity(
            context,
            REQUEST_OPEN_APP,
            Intent(context, MainActivity::class.java).addFlags(
                Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP,
            ),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val copyLatest = PendingIntent.getActivity(
            context,
            REQUEST_COPY_LATEST,
            trampolineIntent(context, TrampolineActivity.ACTION_COPY_LATEST),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val capture = PendingIntent.getActivity(
            context,
            REQUEST_CAPTURE,
            trampolineIntent(context),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val builder = NotificationCompat.Builder(context, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_foldclip_mark)
            .setContentTitle(preview ?: context.getString(R.string.notification_bar_title))
            .setContentText(context.getString(if (preview == null) R.string.notification_bar_text else R.string.notification_bar_text_latest))
            .setContentIntent(openApp)
            .addAction(
                R.drawable.ic_notification_copy,
                context.getString(R.string.notification_bar_action_copy_latest),
                copyLatest,
            )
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
        if (preview != null) {
            builder.setStyle(
                NotificationCompat.BigTextStyle().bigText("$preview\n${context.getString(R.string.notification_bar_text_latest)}"),
            )
        }
        return builder.build()
    }

    private companion object {
        const val CHANNEL_ID = "foldclip_notification_bar"
        const val REQUEST_OPEN_APP = 0
        const val REQUEST_CAPTURE = 1
        const val REQUEST_COPY_LATEST = 2
    }
}
