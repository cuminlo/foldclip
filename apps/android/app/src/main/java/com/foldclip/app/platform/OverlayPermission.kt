package com.foldclip.app.platform

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.Settings

/** `SYSTEM_ALERT_WINDOW` checks and the system grant screen; failures never escape as crashes. */
object OverlayPermission {
    fun isGranted(context: Context): Boolean = try {
        Settings.canDrawOverlays(context.applicationContext)
    } catch (_: Throwable) {
        false
    }

    fun settingsIntent(context: Context): Intent =
        Intent(
            Settings.ACTION_MANAGE_OVERLAY_PERMISSION,
            Uri.parse("package:${context.packageName}"),
        ).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)

    fun openSettings(context: Context): Boolean = try {
        context.applicationContext.startActivity(settingsIntent(context.applicationContext))
        true
    } catch (_: Throwable) {
        false
    }
}
