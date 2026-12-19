package com.foldclip.app.core

import java.io.File
import java.io.IOException

/** Owns the on-device `Local Cache` directory (SQLite index + thumbnails). Never the Sync Folder. */
object LocalCache {
    /**
     * Deletes everything inside [dir] and recreates it so Core rebuilds its index from the Sync
     * Folder on the next `open`. Must run only while no engine holds the directory open.
     */
    fun rebuild(dir: File) {
        if (dir.exists() && !dir.deleteRecursively()) {
            throw IOException("无法清空 Local Cache：${dir.path}")
        }
        if (!dir.isDirectory && !dir.mkdirs()) {
            throw IOException("无法创建 Local Cache 目录：${dir.path}")
        }
    }
}
