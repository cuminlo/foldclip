package com.foldclip.app.core

import uniffi.foldclip_ffi.DisplayConfig
import uniffi.foldclip_ffi.HistoryConfig
import uniffi.foldclip_ffi.SyncConfig

enum class ConfigField(val label: String) {
    MAX_ITEMS("历史条数上限"),
    MAX_AGE_DAYS("历史保留天数"),
    MAX_IMAGE_SIZE_MB("图片大小上限 (MB)"),
    MAX_TEXT_SIZE_MB("文本大小上限 (MB)"),
    DEFAULT_VISIBLE_HISTORY("默认可见条数"),
    FOLD_GROUP_SIZE("Fold Group 大小"),
}

data class ConfigValidation(val config: SyncConfig?, val errors: Map<ConfigField, String>) {
    val isValid: Boolean get() = errors.isEmpty()
}

/** Every policy field as typed text, so `config.toml` stays editable while input is incomplete. */
data class ConfigDraft(
    val maxItems: String,
    val maxAgeDays: String,
    val maxImageSizeMb: String,
    val maxTextSizeMb: String,
    val moveToTopOnPaste: Boolean,
    val defaultVisibleHistory: String,
    val foldGroupSize: String,
) {
    fun validation(schema: UInt): ConfigValidation {
        val errors = linkedMapOf<ConfigField, String>()

        fun uint(field: ConfigField, raw: String, min: UInt): UInt? {
            val value = raw.trim().toUIntOrNull()
            when {
                value == null -> errors[field] = "请输入整数"
                value < min -> errors[field] = "不能小于 $min"
            }
            return value
        }

        val parsedMaxItems = uint(ConfigField.MAX_ITEMS, maxItems, 0u)
        val parsedMaxAgeDays = uint(ConfigField.MAX_AGE_DAYS, maxAgeDays, 0u)
        val parsedMaxImageSizeMb = uint(ConfigField.MAX_IMAGE_SIZE_MB, maxImageSizeMb, 1u)
        val parsedMaxTextSizeMb = uint(ConfigField.MAX_TEXT_SIZE_MB, maxTextSizeMb, 1u)
        val parsedVisible = uint(ConfigField.DEFAULT_VISIBLE_HISTORY, defaultVisibleHistory, 1u)
        val parsedFoldGroupSize = uint(ConfigField.FOLD_GROUP_SIZE, foldGroupSize, 1u)

        val config = if (errors.isEmpty()) {
            SyncConfig(
                schema = schema,
                history = HistoryConfig(
                    maxItems = parsedMaxItems!!,
                    maxAgeDays = parsedMaxAgeDays!!,
                    maxImageSizeMb = parsedMaxImageSizeMb!!,
                    maxTextSizeMb = parsedMaxTextSizeMb!!,
                    moveToTopOnPaste = moveToTopOnPaste,
                ),
                display = DisplayConfig(defaultVisibleHistory = parsedVisible!!, foldGroupSize = parsedFoldGroupSize!!),
            )
        } else {
            null
        }
        return ConfigValidation(config, errors)
    }

    fun valueFor(field: ConfigField): String = when (field) {
        ConfigField.MAX_ITEMS -> maxItems
        ConfigField.MAX_AGE_DAYS -> maxAgeDays
        ConfigField.MAX_IMAGE_SIZE_MB -> maxImageSizeMb
        ConfigField.MAX_TEXT_SIZE_MB -> maxTextSizeMb
        ConfigField.DEFAULT_VISIBLE_HISTORY -> defaultVisibleHistory
        ConfigField.FOLD_GROUP_SIZE -> foldGroupSize
    }

    fun withValue(field: ConfigField, value: String): ConfigDraft = when (field) {
        ConfigField.MAX_ITEMS -> copy(maxItems = value)
        ConfigField.MAX_AGE_DAYS -> copy(maxAgeDays = value)
        ConfigField.MAX_IMAGE_SIZE_MB -> copy(maxImageSizeMb = value)
        ConfigField.MAX_TEXT_SIZE_MB -> copy(maxTextSizeMb = value)
        ConfigField.DEFAULT_VISIBLE_HISTORY -> copy(defaultVisibleHistory = value)
        ConfigField.FOLD_GROUP_SIZE -> copy(foldGroupSize = value)
    }

    companion object {
        fun from(config: SyncConfig): ConfigDraft = ConfigDraft(
            maxItems = config.history.maxItems.toString(),
            maxAgeDays = config.history.maxAgeDays.toString(),
            maxImageSizeMb = config.history.maxImageSizeMb.toString(),
            maxTextSizeMb = config.history.maxTextSizeMb.toString(),
            moveToTopOnPaste = config.history.moveToTopOnPaste,
            defaultVisibleHistory = config.display.defaultVisibleHistory.toString(),
            foldGroupSize = config.display.foldGroupSize.toString(),
        )
    }
}
