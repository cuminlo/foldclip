package com.foldclip.app.core

import uniffi.foldclip_ffi.ConfigSnapshot
import uniffi.foldclip_ffi.SyncFolderStats

/** Plain-language summaries for the Settings screen; kept free of Android types for unit tests. */
object StatsFormatting {
    fun summary(stats: SyncFolderStats): String =
        "历史 ${stats.historyCount} · 已固定 ${stats.pinnedCount} · 片段组 ${stats.snippetGroupCount} · 片段 ${stats.snippetCount} · ${ClipFormatting.byteLabel(stats.totalBytes)}"

    /** One line per config warning, prefixed with the field so a user can find it in `config.toml`. */
    fun warningLines(snapshot: ConfigSnapshot): List<String> =
        snapshot.warnings.map { warning ->
            if (warning.field.isBlank()) warning.message else "${warning.field}：${warning.message}"
        }
}
