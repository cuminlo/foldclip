package com.foldclip.app.platform

import android.content.Context
import android.os.Environment
import com.foldclip.app.core.LocalPaths

object AndroidStoragePaths {
    @Suppress("DEPRECATION")
    fun defaultSyncFolderPath(): String {
        val documents = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOCUMENTS)
        return LocalPaths.defaultSyncFolder(documents.absolutePath)
    }

    /** Fixed subdirectory under context.cacheDir; independent of the user-selected Sync Folder. */
    fun localCacheDir(context: Context): String =
        LocalPaths.localCacheDir(context.cacheDir.absolutePath)
}
