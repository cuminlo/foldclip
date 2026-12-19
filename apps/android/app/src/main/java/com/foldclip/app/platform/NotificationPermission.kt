package com.foldclip.app.platform

import android.Manifest
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.core.app.NotificationManagerCompat

/** Runtime notification permission and the system app-notification settings screen. */
object NotificationPermission {
    /** Null before Android 13, where notification access is controlled only by the system toggle. */
    val permission: String? =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) Manifest.permission.POST_NOTIFICATIONS else null

    fun isGranted(context: Context): Boolean = try {
        NotificationManagerCompat.from(context.applicationContext).areNotificationsEnabled()
    } catch (_: Throwable) {
        false
    }

    fun settingsIntent(context: Context): Intent =
        Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS)
            .putExtra(Settings.EXTRA_APP_PACKAGE, context.packageName)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)

    fun openSettings(context: Context): Boolean {
        val app = context.applicationContext
        return try {
            app.startActivity(settingsIntent(app))
            true
        } catch (_: Throwable) {
            try {
                app.startActivity(
                    Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS)
                        .setData(Uri.parse("package:${app.packageName}"))
                        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
                )
                true
            } catch (_: Throwable) {
                false
            }
        }
    }
}
