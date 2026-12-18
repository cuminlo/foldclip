package com.foldclip.app.core

import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale
import uniffi.foldclip_ffi.FoldGroup

/** Shared display formatting for sizes, timestamps, and fold groups across every screen. */
object Formats {
    private const val KIB = 1024.0
    private val SIZE_UNITS = arrayOf("KB", "MB", "GB", "TB")
    private val TODAY = DateTimeFormatter.ofPattern("HH:mm", Locale.getDefault())
    private val THIS_YEAR = DateTimeFormatter.ofPattern("MM-dd HH:mm", Locale.getDefault())
    private val OLDER = DateTimeFormatter.ofPattern("yyyy-MM-dd", Locale.getDefault())

    fun fileSize(bytes: ULong): String {
        var scaled = bytes.toDouble()
        if (scaled < KIB) return "$bytes B"
        // The first division lands on KB (index 0); keep dividing while the value still fills the next unit.
        scaled /= KIB
        var unit = 0
        while (scaled >= KIB && unit < SIZE_UNITS.lastIndex) {
            scaled /= KIB
            unit++
        }
        val number = if (scaled >= 100) scaled.toLong().toString() else String.format(Locale.US, "%.1f", scaled)
        return "$number ${SIZE_UNITS[unit]}"
    }

    /** `HH:mm` for today, `MM-dd HH:mm` within the current year, `yyyy-MM-dd` otherwise. */
    fun timestamp(
        epochMs: Long,
        nowMs: Long = System.currentTimeMillis(),
        zone: ZoneId = ZoneId.systemDefault(),
    ): String {
        val time = Instant.ofEpochMilli(epochMs).atZone(zone)
        val now = Instant.ofEpochMilli(nowMs).atZone(zone)
        return when {
            time.toLocalDate() == now.toLocalDate() -> time.format(TODAY)
            time.year == now.year -> time.format(THIS_YEAR)
            else -> time.format(OLDER)
        }
    }

    fun foldGroupLabel(group: FoldGroup): String = "${group.startRank}–${group.endRank}"
}
