package com.foldclip.app.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.foldclip_ffi.DisplayConfig
import uniffi.foldclip_ffi.HistoryConfig
import uniffi.foldclip_ffi.SyncConfig

class ConfigDraftTest {
    private val config = SyncConfig(
        schema = 1u,
        history = HistoryConfig(maxItems = 500u, maxAgeDays = 30u, maxImageSizeMb = 10u, maxTextSizeMb = 1u, moveToTopOnPaste = true),
        display = DisplayConfig(defaultVisibleHistory = 10u, foldGroupSize = 10u),
    )

    @Test
    fun `round-trips a config`() {
        val validation = ConfigDraft.from(config).validation(schema = 1u)
        assertTrue(validation.isValid)
        assertEquals(config, validation.config)
    }

    @Test
    fun `rejects non-numeric and below-minimum values per field`() {
        val draft = ConfigDraft(
            maxItems = "abc",
            maxAgeDays = "-1",
            maxImageSizeMb = "0",
            maxTextSizeMb = "1",
            moveToTopOnPaste = false,
            defaultVisibleHistory = "0",
            foldGroupSize = "10",
        )

        val validation = draft.validation(schema = 1u)

        assertFalse(validation.isValid)
        assertNull(validation.config)
        assertEquals(
            setOf(ConfigField.MAX_ITEMS, ConfigField.MAX_AGE_DAYS, ConfigField.MAX_IMAGE_SIZE_MB, ConfigField.DEFAULT_VISIBLE_HISTORY),
            validation.errors.keys,
        )
    }

    @Test
    fun `accepts zero for limits that allow disabling them`() {
        val draft = ConfigDraft.from(config).copy(maxItems = "0", maxAgeDays = "0")
        assertTrue(draft.validation(schema = 1u).isValid)
    }

    @Test
    fun `carries the move-to-top toggle into the config`() {
        val draft = ConfigDraft.from(config).copy(moveToTopOnPaste = false)
        assertEquals(false, draft.validation(schema = 1u).config?.history?.moveToTopOnPaste)
    }
}
