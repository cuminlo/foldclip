package com.foldclip.app.core

import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale
import uniffi.foldclip_ffi.FoldGroup

object Formats {
    private const val KIB = 1024.0
    private val UNITS = arrayOf("KB", "MB", "GB", "TB")
    private val THIS_YEAR = DateTimeFormatter.ofPattern("MM-dd HH:mm", Locale.getDefault())
    private val OLDER = DateTimeFormatter.ofPattern("yyyy-MM-dd", Locale.getDefault())

    fun fileSize(bytes: ULong): String {
        var scaled = bytes.toLong().toDouble()
        if (scaled < KIB) return "${bytes.toLong()} B"
        var unit = 0
        while (scaled >= KIB && unit < UNITS.lastIndex) {
            scaled /= KIB
            unit++
        }
        val number = if (scaled >= 100) scaled.toLong().toString() else String.format(Locale.US, "%.1f", scaled)
        return "$number ${UNITS[unit]}"
    }

    /** Drops the year for recent clips so the row stays compact; tabular digits keep columns aligned. */
    fun timestamp(
        epochMs: Long,
        nowMs: Long = System.currentTimeMillis(),
        zone: ZoneId = ZoneId.systemDefault(),
    ): String {
        val time = Instant.ofEpochMilli(epochMs).atZone(zone)
        val now = Instant.ofEpochMilli(nowMs).atZone(zone)
        return time.format(if (time.year == now.year) THIS_YEAR else OLDER)
    }

    fun foldGroupLabel(group: FoldGroup): String = "${group.startRank}–${group.endRank}"
}
