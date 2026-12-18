package com.foldclip.app.platform

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import com.foldclip.app.core.IdleLruCache
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

/**
 * Memory cache for disk thumbnails. Decoding happens on the IO dispatcher and is single-flight
 * per key; idle entries are evicted by [trimIdle] when the app goes to the background.
 */
class ThumbnailCache(
    private val loader: (path: String, targetPx: Int) -> Bitmap? = ::decodeDiskThumbnail,
    maxBytes: Long = MAX_BYTES,
) {
    private val cache = IdleLruCache<String, Bitmap>(
        maxBytes = maxBytes,
        sizeOf = { it.byteCount.toLong() },
        clock = System::currentTimeMillis,
    )
    private val mutex = Mutex()

    suspend fun load(path: String, targetPx: Int): Bitmap? {
        val key = "$path@$targetPx"
        cache.get(key)?.let { return it }
        return mutex.withLock {
            cache.get(key)?.let { return it }
            val bitmap = withContext(Dispatchers.IO) { loader(path, targetPx) } ?: return null
            cache.put(key, bitmap)
            bitmap
        }
    }

    suspend fun trimIdle() {
        cache.trimIdle(IDLE_MS)
    }

    fun clear() = cache.clear()

    companion object {
        private const val IDLE_MS = 15_000L
        private const val MAX_BYTES = 24L * 1024 * 1024

        /** Decodes roughly [targetPx] wide without ever materializing the full-size image. */
        fun decodeDiskThumbnail(path: String, targetPx: Int): Bitmap? {
            val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            BitmapFactory.decodeFile(path, bounds)
            if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null
            var sampleSize = 1
            while (bounds.outWidth / (sampleSize * 2) >= targetPx && bounds.outHeight / (sampleSize * 2) >= targetPx) {
                sampleSize *= 2
            }
            return BitmapFactory.decodeFile(path, BitmapFactory.Options().apply { inSampleSize = sampleSize })
        }

        /** Decodes an in-memory image so that neither side exceeds [maxPx]; call off the main thread. */
        fun decodeImageBytes(bytes: ByteArray, maxPx: Int): Bitmap? {
            val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
            if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null
            var sampleSize = 1
            while (bounds.outWidth / sampleSize > maxPx || bounds.outHeight / sampleSize > maxPx) {
                sampleSize *= 2
            }
            return BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sampleSize })
        }
    }
}
