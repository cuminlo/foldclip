package com.foldclip.app.core

import java.time.Instant
import java.time.ZoneOffset
import org.junit.Assert.assertEquals
import org.junit.Test

class FormatsTest {
    @Test
    fun `file sizes use binary units with one decimal below 100`() {
        assertEquals("512 B", Formats.fileSize(512uL))
        assertEquals("1.5 KB", Formats.fileSize(1_536uL))
        assertEquals("1.5 MB", Formats.fileSize(1_536uL * 1_024uL))
        assertEquals("120 MB", Formats.fileSize(120uL * 1_024uL * 1_024uL))
    }

    @Test
    fun `timestamps omit the year within the current year`() {
        val shown = Instant.parse("2026-03-05T07:08:00Z").toEpochMilli()
        val now = Instant.parse("2026-12-18T00:00:00Z").toEpochMilli()
        assertEquals("03-05 07:08", Formats.timestamp(shown, nowMs = now, zone = ZoneOffset.UTC))
    }

    @Test
    fun `timestamps include the year for older clips`() {
        val shown = Instant.parse("2025-03-05T07:08:00Z").toEpochMilli()
        val now = Instant.parse("2026-12-18T00:00:00Z").toEpochMilli()
        assertEquals("2025-03-05", Formats.timestamp(shown, nowMs = now, zone = ZoneOffset.UTC))
    }
}
