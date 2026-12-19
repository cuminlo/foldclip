package com.foldclip.app.core

import uniffi.foldclip_ffi.ConfigSnapshot
import uniffi.foldclip_ffi.ConfigWarning
import uniffi.foldclip_ffi.DisplayConfig
import uniffi.foldclip_ffi.HistoryConfig
import uniffi.foldclip_ffi.SyncConfig
import uniffi.foldclip_ffi.SyncFolderStats
import org.junit.Assert.assertEquals
import org.junit.Test

class StatsFormattingTest {
    @Test
    fun summaryListsEveryCounterAndReadableByteSize() {
        val stats = SyncFolderStats(
            historyCount = 12u,
            pinnedCount = 3u,
            snippetGroupCount = 2u,
            snippetCount = 5u,
            totalBytes = 1_500uL * 1024uL * 1024uL,
        )
        assertEquals("历史 12 · 已固定 3 · 片段组 2 · 片段 5 · 1.5 GB", StatsFormatting.summary(stats))
    }

    @Test
    fun warningLinesPrefixTheOffendingField() {
        val snapshot = ConfigSnapshot(
            config = SyncConfig(schema = 1u, history = HistoryConfig(10u, 30u, 5u, 1u, false), display = DisplayConfig(20u, 10u)),
            existed = true,
            warnings = listOf(ConfigWarning("history.max_items", "must be between 1 and 10000")),
        )
        assertEquals(listOf("history.max_items：must be between 1 and 10000"), StatsFormatting.warningLines(snapshot))
    }
}
