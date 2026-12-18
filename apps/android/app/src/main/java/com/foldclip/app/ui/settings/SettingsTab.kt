package com.foldclip.app.ui.settings

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import com.foldclip.app.OpenStatus
import com.foldclip.app.R
import com.foldclip.app.SettingsUiState
import com.foldclip.app.core.ConfigDraft
import com.foldclip.app.core.ConfigField
import com.foldclip.app.core.ShizukuStatus
import com.foldclip.app.core.StatsFormatting
import com.foldclip.app.overlay.OverlayDisabledReason
import com.foldclip.app.ui.CoreVersionChip
import com.foldclip.app.ui.InfoBullet
import com.foldclip.app.ui.PathValue
import com.foldclip.app.ui.SectionCard
import com.foldclip.app.ui.StatusPill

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
    onRefreshPermission: () -> Unit,
    onShizukuEnabledChange: (Boolean) -> Unit,
    onShizukuAuthorize: () -> Unit,
    onShizukuReconnect: () -> Unit,
    onShizukuBlacklistChange: (String) -> Unit,
    onSaveShizukuBlacklist: () -> Unit,
    onToggleOverlay: (Boolean) -> Unit,
    recentEvents: List<String>,
    modifier: Modifier = Modifier,
) {
    val context = LocalContext.current
    val appVersion = remember(context) {
        runCatching { context.packageManager.getPackageInfo(context.packageName, 0).versionName }.getOrNull() ?: "?"
    }
    val config = state.config
    val draft = state.draft
    val validation = if (config != null && draft != null) draft.validation(config.config.schema) else null
    val shizuku = state.shizuku
    val shizukuRuntime = shizuku.runtime
    val shizukuStatus = stringResource(
        when (shizukuRuntime.status) {
            ShizukuStatus.DISABLED -> R.string.settings_shizuku_status_disabled
            ShizukuStatus.NOT_INSTALLED -> R.string.settings_shizuku_status_not_installed
            ShizukuStatus.SERVICE_NOT_RUNNING -> R.string.settings_shizuku_status_service_not_running
            ShizukuStatus.PERMISSION_NOT_GRANTED -> R.string.settings_shizuku_status_permission_not_granted
            ShizukuStatus.READY -> R.string.settings_shizuku_status_ready
            ShizukuStatus.API_DEGRADED -> R.string.settings_shizuku_status_degraded
        },
    )

    Column(
        modifier = modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 16.dp, vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        Text(text = stringResource(R.string.tab_settings), style = MaterialTheme.typography.headlineSmall)

        SectionCard {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(text = stringResource(R.string.settings_sync_folder), style = MaterialTheme.typography.titleMedium)
                PathValue(text = open.syncFolderPath)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    StatusPill(text = stringResource(R.string.settings_core_open))
                    TextButton(onClick = onRefreshPermission) {
                        Text(stringResource(R.string.settings_refresh_permission))
                    }
                }
                OutlinedButton(onClick = onChangeSyncFolder) {
                    Text(stringResource(R.string.settings_change_sync_folder))
                }
                InfoBullet(text = stringResource(R.string.settings_sync_folder_switch_hint))
                InfoBullet(text = stringResource(R.string.settings_sync_folder_readonly_hint))
            }
        }

        SectionCard {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(text = stringResource(R.string.settings_local_cache), style = MaterialTheme.typography.titleMedium)
                PathValue(text = open.cacheDirPath)
                state.stats?.let { stats ->
                    Text(text = StatsFormatting.summary(stats), style = MaterialTheme.typography.bodyMedium)
                }
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedButton(onClick = onReconcile, enabled = !state.reconciling) {
                        if (state.reconciling) {
                            CircularProgressIndicator(modifier = Modifier.size(18.dp), strokeWidth = 2.dp)
                            Text(stringResource(R.string.settings_reconciling), modifier = Modifier.padding(start = 8.dp))
                        } else {
                            Icon(Icons.Filled.Refresh, contentDescription = null, modifier = Modifier.size(18.dp))
                            Text(stringResource(R.string.settings_reconcile_now), modifier = Modifier.padding(start = 8.dp))
                        }
                    }
                    OutlinedButton(onClick = onRebuildCache, enabled = !state.rebuildingCache) {
                        if (state.rebuildingCache) {
                            CircularProgressIndicator(modifier = Modifier.size(18.dp), strokeWidth = 2.dp)
                            Text(stringResource(R.string.settings_rebuilding_cache), modifier = Modifier.padding(start = 8.dp))
                        } else {
                            Text(stringResource(R.string.settings_rebuild_cache))
                        }
                    }
                }
                InfoBullet(text = stringResource(R.string.settings_local_cache_hint))
            }
        }

        SectionCard {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text(text = stringResource(R.string.settings_overlay_title), style = MaterialTheme.typography.titleMedium)
                        InfoBullet(text = stringResource(R.string.settings_overlay_hint))
                    }
                    Switch(checked = state.overlayEnabled, onCheckedChange = onToggleOverlay)
                }
                val disabledReason = state.overlayDisabledReason
                when {
                    disabledReason != null -> InfoBullet(text = stringResource(overlayStatusText(disabledReason)))
                    !state.overlayPermissionGranted ->
                        InfoBullet(text = stringResource(R.string.settings_overlay_permission_missing))
                    state.overlayRunning ->
                        InfoBullet(text = stringResource(R.string.settings_overlay_status_running))
                    state.overlayEnabled ->
                        InfoBullet(text = stringResource(R.string.settings_overlay_status_starting))
                }
            }
        }

        SectionCard {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(text = stringResource(R.string.settings_config_title), style = MaterialTheme.typography.titleMedium)
                if (config == null || draft == null || validation == null) {
                    Text(text = stringResource(R.string.settings_config_loading), color = MaterialTheme.colorScheme.onSurfaceVariant)
                } else {
                    if (!config.existed) {
                        InfoBullet(text = stringResource(R.string.settings_config_missing))
                    }
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        ConfigField.entries.forEach { field ->
                            ConfigFieldInput(
                                field = field,
                                value = draft.valueFor(field),
                                error = validation.errors[field],
                                onValueChange = { onDraftChange(draft.withValue(field, it)) },
                                modifier = Modifier.weight(1f),
                            )
                        }
                    }
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text(text = stringResource(R.string.settings_move_to_top), style = MaterialTheme.typography.bodyLarge)
                            Text(
                                text = stringResource(R.string.settings_move_to_top_hint),
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                        Switch(checked = draft.moveToTopOnPaste, onCheckedChange = onToggleMoveToTop)
                    }
                    Button(onClick = onSaveConfig) {
                        Text(stringResource(R.string.settings_save_config))
                    }
                    state.configMessage?.let { message ->
                        Text(text = message, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.primary)
                    }
                    if (config.warnings.isNotEmpty()) {
                        Surface(
                            shape = MaterialTheme.shapes.medium,
                            color = MaterialTheme.colorScheme.tertiaryContainer,
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Column(
                                modifier = Modifier.padding(12.dp),
                                verticalArrangement = Arrangement.spacedBy(6.dp),
                            ) {
                                StatsFormatting.warningLines(config).forEach { line ->
                                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                        Icon(
                                            Icons.Filled.Warning,
                                            contentDescription = null,
                                            tint = MaterialTheme.colorScheme.onTertiaryContainer,
                                            modifier = Modifier.size(18.dp),
                                        )
                                        Text(
                                            text = line,
                                            style = MaterialTheme.typography.bodySmall,
                                            color = MaterialTheme.colorScheme.onTertiaryContainer,
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        SectionCard {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(text = stringResource(R.string.settings_shizuku_title), style = MaterialTheme.typography.titleMedium)
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text(text = stringResource(R.string.settings_shizuku_enable), style = MaterialTheme.typography.bodyLarge)
                        Text(
                            text = stringResource(R.string.settings_shizuku_enable_hint),
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    Switch(checked = shizukuRuntime.enabled, onCheckedChange = onShizukuEnabledChange)
                }
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    StatusPill(text = shizukuStatus, positive = shizukuRuntime.status == ShizukuStatus.READY)
                    if (shizukuRuntime.listening) {
                        StatusPill(text = stringResource(R.string.settings_shizuku_listening), positive = true)
                    }
                }
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Button(
                        onClick = onShizukuAuthorize,
                        enabled = shizukuRuntime.enabled && shizukuRuntime.installed &&
                            shizukuRuntime.binderRunning && shizukuRuntime.degradedReason == null &&
                            !shizukuRuntime.permissionGranted,
                    ) {
                        Text(stringResource(R.string.settings_shizuku_authorize))
                    }
                    OutlinedButton(
                        onClick = onShizukuReconnect,
                        enabled = shizukuRuntime.enabled && shizukuRuntime.installed,
                    ) {
                        Text(stringResource(R.string.settings_shizuku_reconnect))
                    }
                }
                InfoBullet(text = stringResource(R.string.settings_shizuku_diagnostics_hint))
                shizukuRuntime.degradedReason?.let { reason ->
                    Text(
                        text = stringResource(R.string.settings_shizuku_degraded_reason, reason),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.error,
                    )
                }
                Text(
                    text = stringResource(R.string.settings_shizuku_blacklist_title),
                    style = MaterialTheme.typography.labelLarge,
                )
                OutlinedTextField(
                    value = shizuku.blacklistInput,
                    onValueChange = onShizukuBlacklistChange,
                    modifier = Modifier.fillMaxWidth(),
                    label = { Text(stringResource(R.string.settings_shizuku_blacklist_label)) },
                    placeholder = { Text(stringResource(R.string.settings_shizuku_blacklist_placeholder)) },
                    minLines = 3,
                    maxLines = 6,
                )
                InfoBullet(text = stringResource(R.string.settings_shizuku_blacklist_hint))
                OutlinedButton(onClick = onSaveShizukuBlacklist) {
                    Text(stringResource(R.string.settings_shizuku_save_blacklist))
                }
                shizuku.blacklistMessage?.let { message ->
                    Text(
                        text = message,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.primary,
                    )
                }
            }
        }

        SectionCard {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(text = stringResource(R.string.settings_diagnostics), style = MaterialTheme.typography.titleMedium)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    CoreVersionChip(coreVersion = open.coreVersion)
                    StatusPill(text = stringResource(R.string.settings_app_version, appVersion))
                }
                InfoBullet(text = stringResource(R.string.settings_diagnostics_hint))
                Text(
                    text = stringResource(R.string.settings_shizuku_diagnostic_line, shizukuStatus),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                shizukuRuntime.degradedReason?.let { reason ->
                    Text(
                        text = stringResource(R.string.settings_shizuku_diagnostic_degraded, reason),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                if (recentEvents.isEmpty()) {
                    Text(
                        text = stringResource(R.string.settings_no_events),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                } else {
                    Text(text = stringResource(R.string.settings_recent_events), style = MaterialTheme.typography.labelLarge)
                    recentEvents.take(MAX_EVENTS_SHOWN).forEach { event ->
                        Text(
                            text = event,
                            style = MaterialTheme.typography.bodySmall,
                            fontFamily = FontFamily.Monospace,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun ConfigFieldInput(
    field: ConfigField,
    value: String,
    error: String?,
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
        supportingText = if (error != null) ({ Text(error) }) else null,
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
    )
}

private fun overlayStatusText(reason: OverlayDisabledReason): Int = when (reason) {
    OverlayDisabledReason.PermissionMissing -> R.string.settings_overlay_status_permission_missing
    OverlayDisabledReason.PermissionRevoked -> R.string.settings_overlay_status_permission_revoked
    OverlayDisabledReason.WindowError -> R.string.settings_overlay_status_window_error
    OverlayDisabledReason.ServiceStartFailed -> R.string.settings_overlay_status_service_failed
}

private const val MAX_EVENTS_SHOWN = 8
