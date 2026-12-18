package com.foldclip.app.core

/**
 * Pure local path rules shared by onboarding, ViewModel, and JVM tests.
 *
 * The Sync Folder is user-selectable inside shared storage; the Local Cache is always a fixed
 * subdirectory of the app-private cache directory and must never live inside the Sync Folder.
 */
object LocalPaths {
    const val SYNC_FOLDER_DIR_NAME = "foldclip"
    const val CACHE_DIR_NAME = "foldclip"

    fun defaultSyncFolder(documentsDirectory: String): String =
        normalizeLocalPath("$documentsDirectory/$SYNC_FOLDER_DIR_NAME")

    fun localCacheDir(applicationCacheDir: String): String =
        normalizeLocalPath("$applicationCacheDir/$CACHE_DIR_NAME")

    fun normalizeLocalPath(raw: String): String {
        val trimmed = raw.trim()
        if (trimmed.isEmpty()) return ""
        val collapsed = trimmed.replace(Regex("/+"), "/")
        if (collapsed == "/") return "/"
        return collapsed.trimEnd('/').ifEmpty { "/" }
    }

    fun isPathInsideOrSame(child: String, parent: String): Boolean {
        val normalizedChild = normalizeLocalPath(child)
        val normalizedParent = normalizeLocalPath(parent)
        if (normalizedChild.isEmpty() || normalizedParent.isEmpty()) return false
        if (normalizedParent == "/") return normalizedChild.startsWith("/")
        return normalizedChild == normalizedParent || normalizedChild.startsWith("$normalizedParent/")
    }

    data class Validation(val path: String?, val error: String?) {
        val isValid: Boolean get() = error == null
    }

    fun validateSyncFolder(raw: String, localCacheDir: String): Validation {
        val normalized = normalizeLocalPath(raw)
        val error = when {
            normalized.isEmpty() -> "请输入 Sync Folder 路径"
            normalized.contains('\u0000') -> "路径包含无效字符"
            !normalized.startsWith("/") -> "请输入以 / 开头的本地绝对路径"
            normalized == "/" -> "不能直接使用根目录，请选择一个子目录"
            normalized.split('/').any { it == "." || it == ".." } ->
                "路径不能包含 . 或 .. 路径段"
            isPathInsideOrSame(localCacheDir, normalized) ->
                "Local Cache 不能位于 Sync Folder 内，请选择其他目录"
            isPathInsideOrSame(normalized, localCacheDir) ->
                "Sync Folder 不能位于 Local Cache 内，请选择其他目录"
            else -> null
        }
        return if (error == null) Validation(normalized, null) else Validation(null, error)
    }
}
