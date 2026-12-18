package com.foldclip.app.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.foldclip.app.FoldclipUiState

@Composable
fun PermissionScreen(
    state: FoldclipUiState,
    onRequestPermission: () -> Unit,
    onRefreshPermission: () -> Unit,
) {
    Column(
        modifier = Modifier
            .fillMaxSize()
            .windowInsetsPadding(WindowInsets.safeDrawing)
            .imePadding()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 20.dp, vertical = 18.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        BrandHeader(
            subtitle = "本地优先的剪贴板历史",
            coreVersion = state.coreVersion,
        )

        SectionCard(
            containerColor = MaterialTheme.colorScheme.primaryContainer,
            contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
            borderColor = MaterialTheme.colorScheme.primaryContainer,
        ) {
            Text(
                text = "让 Foldclip 访问本地文件",
                style = MaterialTheme.typography.displaySmall,
                color = MaterialTheme.colorScheme.onPrimaryContainer,
            )
            Spacer(modifier = Modifier.height(10.dp))
            Text(
                text = "Android 11 及以上需要「所有文件访问权限」，Foldclip 才能读取并同步你选择的 Sync Folder 目录。",
                style = MaterialTheme.typography.bodyLarge,
                color = MaterialTheme.colorScheme.onPrimaryContainer,
            )
        }

        SectionCard {
            Text(
                text = "为什么需要此权限",
                style = MaterialTheme.typography.titleMedium,
            )
            Spacer(modifier = Modifier.height(12.dp))
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                InfoBullet("Sync Folder 默认位于 Documents/foldclip，用于在你的设备和同步工具之间共享剪贴内容。")
                InfoBullet("Local Cache 固定在应用私有缓存目录中，不会写入 Sync Folder。")
                InfoBullet("Foldclip 仅访问你指定的 Sync Folder 和应用私有目录，不扫描其他无关文件。")
                InfoBullet("该权限可以随时在系统设置中撤销。")
            }
        }

        if (state.permissionRequested) {
            val launchFailed = state.settingsLaunchFailed
            SectionCard(
                containerColor = if (launchFailed) {
                    MaterialTheme.colorScheme.errorContainer
                } else {
                    MaterialTheme.colorScheme.secondaryContainer
                },
                contentColor = if (launchFailed) {
                    MaterialTheme.colorScheme.onErrorContainer
                } else {
                    MaterialTheme.colorScheme.onSecondaryContainer
                },
                borderColor = if (launchFailed) {
                    MaterialTheme.colorScheme.errorContainer
                } else {
                    MaterialTheme.colorScheme.secondaryContainer
                },
            ) {
                Text(
                    text = if (launchFailed) "无法打开系统权限设置" else "尚未获得文件访问权限",
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                )
                Spacer(modifier = Modifier.height(6.dp))
                Text(
                    text = if (launchFailed) {
                        "请手动前往 系统设置 → 应用 → Foldclip → 权限 → 所有文件访问权限，开启开关后返回并点击「刷新授权状态」。"
                    } else {
                        "如果刚刚从系统设置返回但仍停留在此页面，请再次点击「重新请求授权」，并在系统设置中开启「允许访问所有文件」。"
                    },
                    style = MaterialTheme.typography.bodyMedium,
                )
            }
        }

        Button(
            onClick = onRequestPermission,
            modifier = Modifier
                .fillMaxWidth()
                .height(54.dp),
            shape = MaterialTheme.shapes.small,
        ) {
            Text(
                text = if (state.permissionRequested) "重新请求授权" else "授予文件访问权限",
                style = MaterialTheme.typography.labelLarge,
            )
        }

        OutlinedButton(
            onClick = onRefreshPermission,
            modifier = Modifier
                .fillMaxWidth()
                .height(50.dp),
            shape = MaterialTheme.shapes.small,
        ) {
            Text(
                text = "刷新授权状态",
                style = MaterialTheme.typography.labelLarge,
            )
        }

        Text(
            text = "Android 11+ · 所有文件访问权限（MANAGE_EXTERNAL_STORAGE）",
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(top = 4.dp),
        )
    }
}
