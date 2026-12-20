package com.foldclip.app.ui.settings

import android.content.res.Configuration
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import com.foldclip.app.ConfigFeedback
import com.foldclip.app.OpenStatus
import com.foldclip.app.R
import com.foldclip.app.SettingsUiState
import com.foldclip.app.ShizukuUiState
import com.foldclip.app.core.ConfigDraft
import com.foldclip.app.core.ConfigField
import com.foldclip.app.core.ShizukuRuntimeState
import com.foldclip.app.core.ShizukuStatus
import com.foldclip.app.core.StatsFormatting
import com.foldclip.app.notification.ClipboardNotificationDisabledReason
import com.foldclip.app.ui.ActionRow
import com.foldclip.app.ui.ExplainerSheet
import com.foldclip.app.ui.FoldclipSizes
import com.foldclip.app.ui.FoldclipSpacing
import com.foldclip.app.ui.FoldclipTheme
import com.foldclip.app.ui.LoadingState
import com.foldclip.app.ui.SectionHeader
import com.foldclip.app.ui.SwitchRow
import com.foldclip.app.ui.ValueRow
import com.foldclip.app.ui.icons.FoldclipIcons
import com.foldclip.app.ui.rowColors
import uniffi.foldclip_ffi.ConfigSnapshot
import uniffi.foldclip_ffi.DisplayConfig
import uniffi.foldclip_ffi.HistoryConfig
import uniffi.foldclip_ffi.SyncConfig
import uniffi.foldclip_ffi.SyncFolderStats

/** Dotted `config.toml` paths Core reports in warnings, mapped to the field that edits them. */
private val CONFIG_FIELD_PATHS: Map<String, ConfigField> = mapOf(
    "history.max_items" to ConfigField.MAX_ITEMS,
    "history.max_age_days" to ConfigField.MAX_AGE_DAYS,
    "history.max_image_size_mb" to ConfigField.MAX_IMAGE_SIZE_MB,
    "history.max_text_size_mb" to ConfigField.MAX_TEXT_SIZE_MB,
    "display.default_visible_history" to ConfigField.DEFAULT_VISIBLE_HISTORY,
    "display.fold_group_size" to ConfigField.FOLD_GROUP_SIZE,
)

/** The single bottom sheet open at a time: one ⓘ per section plus the recent-events sheet. */
private enum class SettingsSheet(val titleRes: Int, val bodyRes: Int) {
    SYNC(R.string.settings_sync_info_title, R.string.settings_sync_info_body),
    CAPTURE(R.string.settings_section_capture, R.string.settings_capture_info_body),
    STORAGE(R.string.settings_local_cache, R.string.settings_local_cache_hint),
    CONFIG(R.string.settings_config_info_title, R.string.settings_config_info_body),
    SHIZUKU(R.string.settings_shizuku_title, R.string.settings_shizuku_info_body),
    DIAGNOSTICS(R.string.settings_diagnostics, R.string.settings_diagnostics_hint),
    EVENTS(R.string.settings_recent_events, R.string.settings_no_events),
}

@Composable
fun SettingsTab(
    state: SettingsUiState,
    open: OpenStatus.Open,
    onDraftChange: (ConfigDraft) -> Unit,
    onToggleMoveToTop: (Boolean) -> Unit,
    onSaveConfig: () -> Unit,
    onReconcile: () -> Unit,
    onRebuildCache: () -> Unit,
    onChangeSyncFolder: () -> Unit,
    onShizukuEnabledChange: (Boolean) -> Unit,
    onShizukuAuthorize: () -> Unit,
    onShizukuReconnect: () -> Unit,
    onShizukuBlacklistChange: (String) -> Unit,
    onSaveShizukuBlacklist: () -> Unit,
    onToggleNotification: (Boolean) -> Unit,
    recentEvents: List<String>,
    modifier: Modifier = Modifier,
) {
    var advancedExpanded by rememberSaveable { mutableStateOf(false) }
    SettingsContent(
        state = state,
        open = open,
        advancedExpanded = advancedExpanded,
        onToggleAdvanced = { advancedExpanded = !advancedExpanded },
        onDraftChange = onDraftChange,
        onToggleMoveToTop = onToggleMoveToTop,
        onSaveConfig = onSaveConfig,
        onReconcile = onReconcile,
        onRebuildCache = onRebuildCache,
        onChangeSyncFolder = onChangeSyncFolder,
        onShizukuEnabledChange = onShizukuEnabledChange,
        onShizukuAuthorize = onShizukuAuthorize,
        onShizukuReconnect = onShizukuReconnect,
        onShizukuBlacklistChange = onShizukuBlacklistChange,
        onSaveShizukuBlacklist = onSaveShizukuBlacklist,
        onToggleNotification = onToggleNotification,
        recentEvents = recentEvents,
        modifier = modifier,
    )
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun SettingsContent(
    state: SettingsUiState,
    open: OpenStatus.Open,
    advancedExpanded: Boolean,
    onToggleAdvanced: () -> Unit,
    onDraftChange: (ConfigDraft) -> Unit,
    onToggleMoveToTop: (Boolean) -> Unit,
    onSaveConfig: () -> Unit,
    onReconcile: () -> Unit,
    onRebuildCache: () -> Unit,
    onChangeSyncFolder: () -> Unit,
    onShizukuEnabledChange: (Boolean) -> Unit,
    onShizukuAuthorize: () -> Unit,
    onShizukuReconnect: () -> Unit,
    onShizukuBlacklistChange: (String) -> Unit,
    onSaveShizukuBlacklist: () -> Unit,
    onToggleNotification: (Boolean) -> Unit,
    recentEvents: List<String>,
    modifier: Modifier = Modifier,
) {
    val context = LocalContext.current
    val appVersion = remember(context) {
        runCatching { context.packageManager.getPackageInfo(context.packageName, 0).versionName }.getOrNull() ?: "?"
    }
    var sheet by remember { mutableStateOf<SettingsSheet?>(null) }
    val stats = state.stats

    Column(modifier = modifier.fillMaxSize()) {
        TopAppBar(title = { Text(stringResource(R.string.tab_settings)) })
        Column(
            modifier = Modifier
                .verticalScroll(rememberScrollState())
                .padding(bottom = FoldclipSpacing.lg),
        ) {
            SectionHeader(title = stringResource(R.string.settings_section_sync), onInfo = { sheet = SettingsSheet.SYNC })
            ValueRow(
                headline = stringResource(R.string.settings_sync_folder),
                value = open.syncFolderPath,
                trailing = {
                    TextButton(onClick = onChangeSyncFolder) { Text(stringResource(R.string.action_change)) }
                },
            )
            ActionRow(
                headline = stringResource(R.string.settings_reconcile_now),
                onClick = onReconcile,
                enabled = !state.reconciling,
                trailing = { if (state.reconciling) InlineProgress() },
            )
            SectionDivider()

            SectionHeader(title = stringResource(R.string.settings_section_capture), onInfo = { sheet = SettingsSheet.CAPTURE })
            SwitchRow(
                headline = stringResource(R.string.settings_notification_title),
                checked = state.notificationEnabled,
                onCheckedChange = onToggleNotification,
                supporting = notificationStatusLine(state),
            )
            TileRow(
                headline = stringResource(R.string.settings_tile_title),
                supporting = stringResource(R.string.settings_tile_hint),
            )
            SectionDivider()

            SectionHeader(title = stringResource(R.string.settings_section_storage), onInfo = { sheet = SettingsSheet.STORAGE })
            ValueRow(headline = stringResource(R.string.settings_local_cache), value = open.cacheDirPath)
            if (stats != null) {
                ValueRow(
                    headline = stringResource(R.string.settings_stats_title),
                    value = StatsFormatting.summary(stats),
                    monospace = false,
                )
            }
            ActionRow(
                headline = stringResource(R.string.settings_rebuild_cache),
                onClick = onRebuildCache,
                enabled = !state.rebuildingCache,
                trailing = { if (state.rebuildingCache) InlineProgress() },
            )
            SectionDivider()

            AdvancedSection(
                expanded = advancedExpanded,
                onToggleExpanded = onToggleAdvanced,
                state = state,
                open = open,
                appVersion = appVersion,
                onOpenSheet = { sheet = it },
                onDraftChange = onDraftChange,
                onToggleMoveToTop = onToggleMoveToTop,
                onSaveConfig = onSaveConfig,
                onShizukuEnabledChange = onShizukuEnabledChange,
                onShizukuAuthorize = onShizukuAuthorize,
                onShizukuReconnect = onShizukuReconnect,
                onShizukuBlacklistChange = onShizukuBlacklistChange,
                onSaveShizukuBlacklist = onSaveShizukuBlacklist,
            )
        }
    }

    sheet?.let { target ->
        ExplainerSheet(
            title = stringResource(target.titleRes),
            body = if (target == SettingsSheet.EVENTS && recentEvents.isNotEmpty()) {
                recentEvents.take(MAX_EVENTS_SHOWN).joinToString("\n")
            } else {
                stringResource(target.bodyRes)
            },
            onDismiss = { sheet = null },
        )
    }
}

/** Collapsed by default; holds the three rarely used subsections. */
@Composable
private fun AdvancedSection(
    expanded: Boolean,
    onToggleExpanded: () -> Unit,
    state: SettingsUiState,
    open: OpenStatus.Open,
    appVersion: String,
    onOpenSheet: (SettingsSheet) -> Unit,
    onDraftChange: (ConfigDraft) -> Unit,
    onToggleMoveToTop: (Boolean) -> Unit,
    onSaveConfig: () -> Unit,
    onShizukuEnabledChange: (Boolean) -> Unit,
    onShizukuAuthorize: () -> Unit,
    onShizukuReconnect: () -> Unit,
    onShizukuBlacklistChange: (String) -> Unit,
    onSaveShizukuBlacklist: () -> Unit,
) {
    SectionHeader(
        title = stringResource(R.string.settings_section_advanced),
        modifier = Modifier.clickable { onToggleExpanded() },
        trailing = {
            Icon(
                imageVector = if (expanded) FoldclipIcons.ExpandLess else FoldclipIcons.ExpandMore,
                contentDescription = null,
            )
        },
    )
    if (!expanded) return

    Column(verticalArrangement = Arrangement.spacedBy(FoldclipSpacing.md)) {
        ConfigSection(
            state = state,
            onOpenSheet = onOpenSheet,
            onDraftChange = onDraftChange,
            onToggleMoveToTop = onToggleMoveToTop,
            onSaveConfig = onSaveConfig,
        )
        ShizukuSection(
            state = state.shizuku,
            onOpenSheet = onOpenSheet,
            onShizukuEnabledChange = onShizukuEnabledChange,
            onShizukuAuthorize = onShizukuAuthorize,
            onShizukuReconnect = onShizukuReconnect,
            onShizukuBlacklistChange = onShizukuBlacklistChange,
            onSaveShizukuBlacklist = onSaveShizukuBlacklist,
        )
        DiagnosticsSection(open = open, appVersion = appVersion, onOpenSheet = onOpenSheet)
    }
}

@Composable
private fun ConfigSection(
    state: SettingsUiState,
    onOpenSheet: (SettingsSheet) -> Unit,
    onDraftChange: (ConfigDraft) -> Unit,
    onToggleMoveToTop: (Boolean) -> Unit,
    onSaveConfig: () -> Unit,
) {
    val config = state.config
    val draft = state.draft
    SectionHeader(title = stringResource(R.string.settings_config_title), onInfo = { onOpenSheet(SettingsSheet.CONFIG) })
    if (config == null) {
        LoadingState()
        return
    }
    if (draft == null) {
        MissingConfigLine()
        return
    }

    val validation = draft.validation(config.config.schema)
    val warningsByField = config.warnings.mapNotNull { warning ->
        CONFIG_FIELD_PATHS[warning.field]?.let { field -> field to warning.message }
    }.toMap()
    val unassignedWarnings = StatsFormatting.warningLines(
        config.copy(warnings = config.warnings.filter { it.field !in CONFIG_FIELD_PATHS }),
    )

    Column(verticalArrangement = Arrangement.spacedBy(FoldclipSpacing.md)) {
        if (!config.existed) MissingConfigLine()
        ConfigField.entries.forEach { field ->
            ConfigFieldInput(
                field = field,
                value = draft.valueFor(field),
                error = validation.errors[field],
                warning = warningsByField[field],
                onValueChange = { onDraftChange(draft.withValue(field, it)) },
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = FoldclipSpacing.md),
            )
        }
        SwitchRow(
            headline = stringResource(R.string.settings_move_to_top),
            checked = draft.moveToTopOnPaste,
            onCheckedChange = onToggleMoveToTop,
            supporting = stringResource(R.string.settings_move_to_top_hint),
        )
        Button(
            onClick = onSaveConfig,
            shape = MaterialTheme.shapes.large,
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = FoldclipSpacing.md),
        ) {
            Text(stringResource(R.string.settings_save_config))
        }
        state.configFeedback?.let { feedback ->
            Text(
                text = configFeedbackText(feedback),
                style = MaterialTheme.typography.bodySmall,
                color = if (feedback == ConfigFeedback.Saved) {
                    MaterialTheme.colorScheme.onSurfaceVariant
                } else {
                    MaterialTheme.colorScheme.error
                },
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.padding(horizontal = FoldclipSpacing.md),
            )
        }
        if (unassignedWarnings.isNotEmpty()) {
            Text(
                text = unassignedWarnings.joinToString("\n"),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(horizontal = FoldclipSpacing.md),
            )
        }
    }
}

@Composable
private fun ConfigFieldInput(
    field: ConfigField,
    value: String,
    error: String?,
    warning: String?,
    onValueChange: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    OutlinedTextField(
        value = value,
        onValueChange = onValueChange,
        modifier = modifier,
        label = { Text(field.label) },
        singleLine = true,
        isError = error != null,
        supportingText = when {
            error != null && warning != null -> ({
                Column {
                    Text(text = error)
                    Text(text = warning)
                }
            })
            error != null -> ({ Text(text = error) })
            warning != null -> ({ Text(text = warning) })
            else -> null
        },
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
    )
}

/** Shown when `config.toml` is not in the Sync Folder yet; saving creates it with the shown defaults. */
@Composable
private fun MissingConfigLine() {
    Text(
        text = stringResource(R.string.settings_config_missing),
        style = MaterialTheme.typography.bodyMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.padding(horizontal = FoldclipSpacing.md),
    )
}

@Composable
private fun configFeedbackText(feedback: ConfigFeedback): String = when (feedback) {
    ConfigFeedback.Saved -> stringResource(R.string.settings_config_saved)
    ConfigFeedback.Invalid -> stringResource(R.string.settings_config_invalid)
    is ConfigFeedback.Failed -> stringResource(R.string.settings_config_save_failed, feedback.message)
    ConfigFeedback.Unavailable -> stringResource(R.string.settings_config_unavailable)
}

@Composable
private fun ShizukuSection(
    state: ShizukuUiState,
    onOpenSheet: (SettingsSheet) -> Unit,
    onShizukuEnabledChange: (Boolean) -> Unit,
    onShizukuAuthorize: () -> Unit,
    onShizukuReconnect: () -> Unit,
    onShizukuBlacklistChange: (String) -> Unit,
    onSaveShizukuBlacklist: () -> Unit,
) {
    val runtime = state.runtime
    val status = runtime.status
    val statusText = stringResource(shizukuStatusText(status))

    SectionHeader(title = stringResource(R.string.settings_shizuku_title), onInfo = { onOpenSheet(SettingsSheet.SHIZUKU) })
    SwitchRow(
        headline = stringResource(R.string.settings_shizuku_enable),
        checked = runtime.enabled,
        onCheckedChange = onShizukuEnabledChange,
        supporting = when {
            status == ShizukuStatus.API_DEGRADED && runtime.degradedReason != null ->
                stringResource(R.string.settings_shizuku_degraded_reason, runtime.degradedReason)
            status == ShizukuStatus.READY && runtime.listening -> stringResource(R.string.settings_shizuku_listening)
            else -> statusText
        },
    )
    ActionRow(
        headline = stringResource(R.string.settings_shizuku_authorize),
        onClick = onShizukuAuthorize,
        enabled = runtime.enabled && runtime.installed && runtime.binderRunning &&
            runtime.degradedReason == null && !runtime.permissionGranted,
    )
    ActionRow(
        headline = stringResource(R.string.settings_shizuku_reconnect),
        onClick = onShizukuReconnect,
        enabled = runtime.enabled && runtime.installed,
        trailing = {},
    )
    OutlinedTextField(
        value = state.blacklistInput,
        onValueChange = onShizukuBlacklistChange,
        modifier = Modifier
            .fillMaxWidth()
            .padding(start = FoldclipSpacing.md, end = FoldclipSpacing.md, top = FoldclipSpacing.sm),
        label = { Text(stringResource(R.string.settings_shizuku_blacklist_label)) },
        placeholder = { Text(stringResource(R.string.settings_shizuku_blacklist_placeholder)) },
        minLines = 2,
        supportingText = state.blacklistMessage?.let { message -> ({ Text(text = message) }) },
    )
    Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
        TextButton(onClick = onSaveShizukuBlacklist) { Text(stringResource(R.string.settings_shizuku_save_blacklist)) }
    }
}

private fun shizukuStatusText(status: ShizukuStatus): Int = when (status) {
    ShizukuStatus.DISABLED -> R.string.status_off
    ShizukuStatus.NOT_INSTALLED -> R.string.settings_shizuku_status_not_installed
    ShizukuStatus.SERVICE_NOT_RUNNING -> R.string.settings_shizuku_status_service_not_running
    ShizukuStatus.PERMISSION_NOT_GRANTED -> R.string.settings_shizuku_status_permission_not_granted
    ShizukuStatus.READY -> R.string.settings_shizuku_status_ready
    ShizukuStatus.API_DEGRADED -> R.string.settings_shizuku_status_degraded
}

@Composable
private fun DiagnosticsSection(
    open: OpenStatus.Open,
    appVersion: String,
    onOpenSheet: (SettingsSheet) -> Unit,
) {
    SectionHeader(title = stringResource(R.string.settings_diagnostics), onInfo = { onOpenSheet(SettingsSheet.DIAGNOSTICS) })
    ValueRow(headline = stringResource(R.string.settings_app_version_label), value = appVersion, monospace = false)
    ValueRow(headline = stringResource(R.string.settings_core_version_label), value = open.coreVersion, monospace = false)
    ActionRow(headline = stringResource(R.string.settings_recent_events), onClick = { onOpenSheet(SettingsSheet.EVENTS) })
}

/**
 * The one status line under the notification switch; same precedence as before the rewrite.
 * Always present so the row keeps its height when the switch flips.
 */
@Composable
private fun notificationStatusLine(state: SettingsUiState): String {
    val disabledReason = state.notificationDisabledReason
    return when {
        disabledReason != null -> stringResource(notificationStatusText(disabledReason))
        !state.notificationPermissionGranted -> stringResource(R.string.settings_notification_permission_missing)
        state.notificationRunning -> stringResource(R.string.settings_notification_status_running)
        state.notificationEnabled -> stringResource(R.string.settings_notification_status_starting)
        else -> stringResource(R.string.status_off)
    }
}

private fun notificationStatusText(reason: ClipboardNotificationDisabledReason): Int = when (reason) {
    ClipboardNotificationDisabledReason.NotificationPermissionMissing ->
        R.string.settings_notification_status_permission_missing
    ClipboardNotificationDisabledReason.ServiceStartFailed -> R.string.settings_notification_status_service_failed
}

@Composable
private fun SectionDivider() {
    HorizontalDivider(modifier = Modifier.padding(start = FoldclipSpacing.md))
}

@Composable
private fun InlineProgress() {
    CircularProgressIndicator(modifier = Modifier.size(FoldclipSizes.inlineProgress), strokeWidth = 2.dp)
}

/**
 * Quick-settings tile guidance. The tile preview sits on the trailing edge so the headline keeps
 * the same start keyline as every other settings row.
 */
@Composable
private fun TileRow(headline: String, supporting: String) {
    ListItem(
        colors = rowColors(),
        headlineContent = { Text(text = headline) },
        supportingContent = {
            Text(
                text = supporting,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        },
        trailingContent = {
            Box(
                modifier = Modifier
                    .size(FoldclipSizes.iconSlot)
                    .clip(MaterialTheme.shapes.small)
                    .background(MaterialTheme.colorScheme.secondaryContainer),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = FoldclipIcons.Dashboard,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.onSecondaryContainer,
                )
            }
        },
    )
}

private const val MAX_EVENTS_SHOWN = 8

// ---- Previews -------------------------------------------------------------------------------

private val PREVIEW_OPEN = OpenStatus.Open(
    syncFolderPath = "/storage/emulated/0/Documents/foldclip",
    cacheDirPath = "/data/user/0/com.foldclip.app/cache/foldclip",
    coreVersion = "0.1.0",
)

private fun previewConfig() = ConfigSnapshot(
    config = SyncConfig(
        schema = 1u,
        history = HistoryConfig(maxItems = 500u, maxAgeDays = 30u, maxImageSizeMb = 10u, maxTextSizeMb = 1u, moveToTopOnPaste = false),
        display = DisplayConfig(defaultVisibleHistory = 20u, foldGroupSize = 10u),
    ),
    existed = true,
    warnings = emptyList(),
)

@Composable
private fun previewSettings(state: SettingsUiState, advancedExpanded: Boolean = false) {
    SettingsContent(
        state = state,
        open = PREVIEW_OPEN,
        advancedExpanded = advancedExpanded,
        onToggleAdvanced = {},
        onDraftChange = {},
        onToggleMoveToTop = {},
        onSaveConfig = {},
        onReconcile = {},
        onRebuildCache = {},
        onChangeSyncFolder = {},
        onShizukuEnabledChange = {},
        onShizukuAuthorize = {},
        onShizukuReconnect = {},
        onShizukuBlacklistChange = {},
        onSaveShizukuBlacklist = {},
        onToggleNotification = {},
        recentEvents = emptyList(),
    )
}

@Preview(name = "Settings · Default", showBackground = true)
@Composable
private fun SettingsDefaultPreview() {
    FoldclipTheme(dynamicColor = false) {
        previewSettings(SettingsUiState(stats = SyncFolderStats(historyCount = 128u, pinnedCount = 3u, snippetGroupCount = 2u, snippetCount = 7u, totalBytes = 42_000_000uL)))
    }
}

@Preview(name = "Settings · Advanced expanded", showBackground = true)
@Composable
private fun SettingsAdvancedPreview() {
    FoldclipTheme(dynamicColor = false) {
        val config = previewConfig()
        previewSettings(
            SettingsUiState(
                config = config,
                draft = ConfigDraft.from(config.config),
                shizuku = ShizukuUiState(runtime = ShizukuRuntimeState(enabled = true, installed = false)),
            ),
            advancedExpanded = true,
        )
    }
}

@Preview(name = "Settings · Notification running (dark)", showBackground = true, uiMode = Configuration.UI_MODE_NIGHT_YES)
@Composable
private fun SettingsDarkPreview() {
    FoldclipTheme(dynamicColor = false) {
        previewSettings(
            SettingsUiState(notificationEnabled = true, notificationPermissionGranted = true, notificationRunning = true),
        )
    }
}
