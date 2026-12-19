package com.foldclip.app.platform

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Environment
import android.provider.Settings

object AllFilesAccess {
    fun isGranted(): Boolean = Environment.isExternalStorageManager()

    fun appSettingsIntent(packageName: String): Intent =
        Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION)
            .setData(Uri.parse("package:$packageName"))

    /**
     * Opens the Android 11+ all-files-access screen for this app. Returns false instead of crashing
     * when no Settings activity can handle the intent.
     */
    fun openSettings(context: Context): Boolean {
        return try {
            context.startActivity(appSettingsIntent(context.packageName))
            true
        } catch (_: ActivityNotFoundException) {
            try {
                context.startActivity(Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION))
                true
            } catch (_: Exception) {
                false
            }
        } catch (_: Exception) {
            false
        }
    }
}
