package com.foldclip.app.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.foldclip.app.FoldclipUiState
import com.foldclip.app.OpenStatus

@Composable
fun HomeScreen(
    state: FoldclipUiState,
    open: OpenStatus.Open,
    onEditSyncFolder: () -> Unit,
) {
    LazyColumn(
        modifier = Modifier
            .fillMaxSize()
            .windowInsetsPadding(WindowInsets.safeDrawing)
            .imePadding(),
        contentPadding = PaddingValues(horizontal = 20.dp, vertical = 18.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        item {
            BrandHeader(
                subtitle = "本地剪贴板同步",
                coreVersion = open.coreVersion,
            )
        }

        item {
            SectionCard(
                containerColor = MaterialTheme.colorScheme.primaryContainer,
                contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
                borderColor = MaterialTheme.colorScheme.primaryContainer,
            ) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    StatusPill(text = "同步已连接")
                }
                Spacer(modifier = Modifier.height(12.dp))
                Text(
                    text = "Sync Folder 已打开",
                    style = MaterialTheme.typography.headlineSmall,
                    color = MaterialTheme.colorScheme.onPrimaryContainer,
                )
                Spacer(modifier = Modifier.height(4.dp))
                Text(
                    text = "Foldclip 正在监听本地变化，事件会异步转发到应用界面。",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onPrimaryContainer,
                )
            }
        }

        item {
            SectionCard {
                Text(
                    text = "连接状态",
                    style = MaterialTheme.typography.titleMedium,
                )
                Spacer(modifier = Modifier.height(14.dp))
                PathItem(label = "CORE 版本", value = open.coreVersion)
                Spacer(modifier = Modifier.height(12.dp))
                ThinDivider()
                Spacer(modifier = Modifier.height(12.dp))
                PathItem(label = "SYNC FOLDER", value = open.syncFolderPath)
                Spacer(modifier = Modifier.height(12.dp))
                ThinDivider()
                Spacer(modifier = Modifier.height(12.dp))
                PathItem(label = "LOCAL CACHE", value = open.cacheDirPath)
                Spacer(modifier = Modifier.height(12.dp))
                ThinDivider()
                Spacer(modifier = Modifier.height(12.dp))
                PathItem(label = "最近打开结果", value = "打开成功")
            }
        }

        item {
            Button(
                onClick = onEditSyncFolder,
                modifier = Modifier
                    .fillMaxWidth()
                    .height(52.dp),
                shape = MaterialTheme.shapes.small,
            ) {
                Text(
                    text = "更改 Sync Folder 目录",
                    style = MaterialTheme.typography.labelLarge,
                )
            }
        }

        item {
            SectionCard {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = "最近事件",
                        style = MaterialTheme.typography.titleMedium,
                        modifier = Modifier.weight(1f),
                    )
                    Text(
                        text = if (state.recentEvents.isEmpty()) "等待中" else "${state.recentEvents.size} 条",
                        style = MaterialTheme.typography.labelLarge,
                        color = MaterialTheme.colorScheme.primary,
                    )
                }
                Spacer(modifier = Modifier.height(12.dp))
                if (state.recentEvents.isEmpty()) {
                    Text(
                        text = "暂无 Core 事件。History、Pinned、Snippets、冲突检测或配置提示到达时会显示在这里。",
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                } else {
                    Column(verticalArrangement = Arrangement.spacedBy(9.dp)) {
                        state.recentEvents.forEach { event ->
                            InfoBullet(event)
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun PathItem(label: String, value: String) {
    Text(
        text = label,
        style = MaterialTheme.typography.labelLarge,
        color = MaterialTheme.colorScheme.primary,
        fontWeight = FontWeight.SemiBold,
    )
    Spacer(modifier = Modifier.height(5.dp))
    PathValue(text = value)
}

