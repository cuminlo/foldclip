package com.foldclip.app.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.foldclip.app.FoldclipUiState
import com.foldclip.app.OpenStatus

@Composable
fun SetupScreen(
    state: FoldclipUiState,
    onInputChange: (String) -> Unit,
    onUseDefault: () -> Unit,
    onConfirm: () -> Unit,
    onCancel: (() -> Unit)?,
) {
    val isOpening = state.openStatus is OpenStatus.Opening
    val failure = state.openStatus as? OpenStatus.Failed
    val isEditingExisting = onCancel != null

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
            subtitle = if (isEditingExisting) "更改 Sync Folder" else "设置你的 Sync Folder",
            coreVersion = state.coreVersion,
        )

        SectionCard {
            Text(
                text = if (isEditingExisting) "编辑同步目录" else "选择同步目录",
                style = MaterialTheme.typography.headlineSmall,
            )
            Spacer(modifier = Modifier.height(8.dp))
            Text(
                text = "Sync Folder 是你和同步工具之间共享剪贴内容的本地目录。确认后 Foldclip 会在后台监听它，并把变化写入固定在应用私有目录中的 Local Cache。",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Spacer(modifier = Modifier.height(16.dp))
            OutlinedTextField(
                value = state.syncFolderInput,
                onValueChange = onInputChange,
                modifier = Modifier.fillMaxWidth(),
                enabled = !isOpening,
                singleLine = true,
                label = { Text("Sync Folder 路径") },
                supportingText = {
                    Text(text = state.inputError ?: "默认：${state.defaultSyncFolder}")
                },
                isError = state.inputError != null,
                shape = MaterialTheme.shapes.small,
            )
            Spacer(modifier = Modifier.height(4.dp))
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                TextButton(
                    onClick = onUseDefault,
                    enabled = !isOpening,
                ) {
                    Text("使用默认路径")
                }
                Spacer(modifier = Modifier.weight(1f))
                Text(
                    text = "仅支持以 / 开头的本地绝对路径",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }

        SectionCard {
            Text(
                text = "LOCAL CACHE（固定）",
                style = MaterialTheme.typography.labelLarge,
                color = MaterialTheme.colorScheme.primary,
            )
            Spacer(modifier = Modifier.height(8.dp))
            PathValue(text = state.localCacheDir)
            Spacer(modifier = Modifier.height(8.dp))
            Text(
                text = "Local Cache 始终位于应用私有缓存目录（context.cacheDir/foldclip），不会写入 Sync Folder；应用偏好也只保存在应用私有存储中。",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }

        when {
            isOpening -> {
                SectionCard {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        CircularProgressIndicator(
                            modifier = Modifier.size(18.dp),
                            strokeWidth = 2.dp,
                            color = MaterialTheme.colorScheme.primary,
                        )
                        Spacer(modifier = Modifier.size(10.dp))
                        Text(
                            text = "正在打开 Sync Folder…",
                            style = MaterialTheme.typography.titleMedium,
                        )
                    }
                }
            }

            failure != null -> {
                SectionCard(
                    containerColor = MaterialTheme.colorScheme.errorContainer,
                    contentColor = MaterialTheme.colorScheme.onErrorContainer,
                    borderColor = MaterialTheme.colorScheme.errorContainer,
                ) {
                    Text(
                        text = "无法打开 Sync Folder",
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.SemiBold,
                    )
                    Spacer(modifier = Modifier.height(6.dp))
                    Text(
                        text = failure.message,
                        style = MaterialTheme.typography.bodyMedium,
                    )
                    Spacer(modifier = Modifier.height(6.dp))
                    Text(
                        text = "请检查目录路径、存储空间与文件访问权限，编辑目录后可直接重试。",
                        style = MaterialTheme.typography.bodyMedium,
                    )
                }
            }

            else -> {
                val lastOpen = state.openStatus as? OpenStatus.Open
                Text(
                    text = if (lastOpen == null) {
                        "最近打开结果：尚未打开"
                    } else {
                        "最近打开结果：打开成功"
                    },
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }

        Button(
            onClick = onConfirm,
            enabled = !isOpening,
            modifier = Modifier
                .fillMaxWidth()
                .height(54.dp),
            shape = MaterialTheme.shapes.small,
        ) {
            if (isOpening) {
                CircularProgressIndicator(
                    modifier = Modifier.size(18.dp),
                    strokeWidth = 2.dp,
                    color = MaterialTheme.colorScheme.onPrimary,
                )
                Spacer(modifier = Modifier.size(10.dp))
                Text(
                    text = "正在打开…",
                    style = MaterialTheme.typography.labelLarge,
                )
            } else {
                Text(
                    text = if (failure != null) "重试打开" else "确认并打开",
                    style = MaterialTheme.typography.labelLarge,
                )
            }
        }

        if (onCancel != null) {
            OutlinedButton(
                onClick = onCancel,
                enabled = !isOpening,
                modifier = Modifier
                    .fillMaxWidth()
                    .height(50.dp),
                shape = MaterialTheme.shapes.small,
            ) {
                Text(
                    text = "取消",
                    style = MaterialTheme.typography.labelLarge,
                )
            }
        }
    }
}
