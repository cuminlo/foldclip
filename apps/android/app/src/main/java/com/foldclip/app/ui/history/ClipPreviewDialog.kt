package com.foldclip.app.ui.history

import android.graphics.Bitmap
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import com.foldclip.app.R
import com.foldclip.app.core.ClipFormatting
import com.foldclip.app.core.CoreResult
import com.foldclip.app.core.FoldclipRepository
import com.foldclip.app.platform.ThumbnailCache
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import uniffi.foldclip_ffi.ClipKind
import uniffi.foldclip_ffi.ClipSummary

/** Full text or image is only read when the preview is actually opened, never for list rows. */
sealed interface PreviewContent {
    data object Loading : PreviewContent
    data class Text(val text: String, val truncated: Boolean, val fullLength: Int) : PreviewContent
    data class Image(val bitmap: Bitmap) : PreviewContent
    data class Failed(val message: String) : PreviewContent
}

@Composable
fun ClipPreviewDialog(
    clip: ClipSummary,
    repository: FoldclipRepository,
    onCopy: () -> Unit,
    onDismiss: () -> Unit,
) {
    val content by produceState<PreviewContent>(PreviewContent.Loading, clip.relativePath) {
        value = loadPreview(clip, repository)
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = {
            Text(
                text = ClipFormatting.firstLine(clip.previewText).ifEmpty { stringResource(R.string.action_preview) },
                maxLines = 1,
            )
        },
        text = {
            when (val current = content) {
                PreviewContent.Loading -> Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
                    CircularProgressIndicator(modifier = Modifier.size(32.dp))
                }

                is PreviewContent.Failed -> Text(text = current.message, color = MaterialTheme.colorScheme.error)
                is PreviewContent.Text -> Column(Modifier.verticalScroll(rememberScrollState())) {
                    if (current.truncated) {
                        Text(
                            text = stringResource(R.string.preview_truncated, current.fullLength, current.text.length),
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.tertiary,
                        )
                    }
                    Text(text = current.text, style = MaterialTheme.typography.bodyMedium)
                }

                is PreviewContent.Image -> Image(
                    bitmap = current.bitmap.asImageBitmap(),
                    contentDescription = stringResource(R.string.history_image_clip),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(max = 420.dp),
                    contentScale = ContentScale.Fit,
                )
            }
        },
        confirmButton = {
            TextButton(onClick = {
                onDismiss()
                onCopy()
            }) { Text(stringResource(R.string.action_copy)) }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text(stringResource(R.string.action_close)) }
        },
    )
}

private const val TEXT_PREVIEW_LIMIT = 20_000
private const val IMAGE_PREVIEW_MAX_PX = 1600

private suspend fun loadPreview(clip: ClipSummary, repository: FoldclipRepository): PreviewContent {
    if (clip.kind == ClipKind.IMAGE) {
        return when (val result = repository.loadClipImage(clip.relativePath)) {
            is CoreResult.Ok -> withContext(Dispatchers.IO) {
                ThumbnailCache.decodeImageBytes(result.value, IMAGE_PREVIEW_MAX_PX)
            }?.let { PreviewContent.Image(it) } ?: PreviewContent.Failed("无法解码图片")

            is CoreResult.Failed -> PreviewContent.Failed(result.message)
            CoreResult.Unavailable -> PreviewContent.Failed("Sync Folder 尚未打开")
        }
    }
    return when (val result = repository.loadClipText(clip.relativePath)) {
        is CoreResult.Ok -> ClipFormatting.truncate(result.value, TEXT_PREVIEW_LIMIT).let {
            PreviewContent.Text(text = it.text, truncated = it.truncated, fullLength = it.fullLength)
        }

        is CoreResult.Failed -> PreviewContent.Failed(result.message)
        CoreResult.Unavailable -> PreviewContent.Failed("Sync Folder 尚未打开")
    }
}
