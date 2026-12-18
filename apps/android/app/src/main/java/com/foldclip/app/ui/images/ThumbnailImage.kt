package com.foldclip.app.ui.images

import android.graphics.Bitmap
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.dp
import com.foldclip.app.platform.ThumbnailCache

/**
 * Shows the on-disk thumbnail the core produced for a clip. Only [ThumbnailCache] touches files,
 * and it decodes off the main thread; nothing here ever opens the Sync Folder directly.
 */
@Composable
fun ThumbnailImage(
    thumbnailPath: String?,
    cache: ThumbnailCache,
    modifier: Modifier = Modifier,
    contentDescription: String? = null,
) {
    val density = LocalDensity.current
    val targetPx = with(density) { 96.dp.roundToPx() }
    val bitmap by produceState<Bitmap?>(initialValue = null, key1 = thumbnailPath, key2 = targetPx) {
        value = thumbnailPath?.let { cache.load(it, targetPx) }
    }
    val loaded = bitmap
    if (loaded != null) {
        Image(
            bitmap = loaded.asImageBitmap(),
            contentDescription = contentDescription,
            modifier = modifier.clip(RoundedCornerShape(10.dp)),
            contentScale = ContentScale.Crop,
        )
    } else {
        Box(
            modifier = modifier
                .clip(RoundedCornerShape(10.dp))
                .background(androidx.compose.material3.MaterialTheme.colorScheme.surfaceVariant)
                .fillMaxSize(),
        )
    }
}
