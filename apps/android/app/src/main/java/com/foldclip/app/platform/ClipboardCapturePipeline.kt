package com.foldclip.app.platform

import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.net.Uri
import android.os.Build
import android.os.ParcelFileDescriptor
import com.foldclip.app.core.BoundedRead
import com.foldclip.app.core.BoundedReadResult
import com.foldclip.app.core.CaptureClaim
import com.foldclip.app.core.CaptureLimits
import com.foldclip.app.core.ClipboardCapturePolicy
import com.foldclip.app.core.ClipboardCaptureRegistry
import com.foldclip.app.core.ClipboardFingerprint
import com.foldclip.app.core.ClipboardItem
import com.foldclip.app.core.ClipboardLimits
import com.foldclip.app.core.ClipboardSelection
import com.foldclip.app.core.ClipboardSnapshot
import com.foldclip.app.core.ContentUriPolicy
import com.foldclip.app.core.CoreResult
import com.foldclip.app.core.FoldclipRepository
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.FileNotFoundException
import java.io.IOException
import java.util.Locale
import uniffi.foldclip_ffi.ClipWriteOutcome

/** Clipboard payload after sensitive filtering and content:// validation. */
sealed interface ClipboardContent {
    data object Empty : ClipboardContent
    data object Sensitive : ClipboardContent
    data object Unsupported : ClipboardContent
    data class Text(val text: String) : ClipboardContent
    data class Image(val uri: Uri, val mimeType: String?) : ClipboardContent
    data class Failed(val message: String) : ClipboardContent
}

/** Reads the system clipboard synchronously; call only while the activity has input focus. */
object AndroidClipboardReader {
    fun read(context: Context): ClipboardContent {
        val manager = try {
            context.getSystemService(ClipboardManager::class.java)
        } catch (_: Throwable) {
            null
        } ?: return ClipboardContent.Empty

        val clip = try {
            manager.primaryClip
        } catch (_: SecurityException) {
            return ClipboardContent.Failed("无法访问剪贴板")
        } catch (_: Throwable) {
            return ClipboardContent.Failed("无法读取剪贴板")
        } ?: return ClipboardContent.Empty

        val description = clip.description ?: return ClipboardContent.Empty
        if (clip.itemCount <= 0) return ClipboardContent.Empty

        val sensitive = readSensitiveFlag(description)
        // Drop before touching any item payload.
        if (ClipboardCapturePolicy.select(ClipboardSnapshot(sensitiveFlag = sensitive), Build.VERSION.SDK_INT) ==
            ClipboardSelection.Sensitive
        ) {
            return ClipboardContent.Sensitive
        }

        val items = ArrayList<ClipboardItem>(clip.itemCount)
        for (index in 0 until clip.itemCount) {
            val item = clip.getItemAt(index) ?: continue
            val text = item.text?.toString()
            val uri = item.uri?.toString()
            val mime = when {
                !text.isNullOrBlank() -> "text/plain"
                uri != null -> declaredMime(description, index)
                else -> null
            }
            items += ClipboardItem(text = text, uri = uri, mimeType = mime)
        }

        return when (
            val selection = ClipboardCapturePolicy.select(
                ClipboardSnapshot(sensitiveFlag = sensitive, items = items),
                Build.VERSION.SDK_INT,
            )
        ) {
            ClipboardSelection.Empty -> ClipboardContent.Empty
            ClipboardSelection.Sensitive -> ClipboardContent.Sensitive
            ClipboardSelection.Unsupported -> ClipboardContent.Unsupported
            is ClipboardSelection.Text -> ClipboardContent.Text(selection.text)
            is ClipboardSelection.Image -> ClipboardContent.Image(
                uri = Uri.parse(selection.uri),
                mimeType = selection.mimeType,
            )
        }
    }

    @Suppress("DEPRECATION")
    private fun readSensitiveFlag(description: ClipDescription): Boolean? {
        if (Build.VERSION.SDK_INT < ClipboardCapturePolicy.SENSITIVE_API_LEVEL) return null
        return try {
            val extras = description.extras ?: return false
            extras.getBoolean(ClipDescription.EXTRA_IS_SENSITIVE, false)
        } catch (_: Throwable) {
            false
        }
    }

    private fun declaredMime(description: ClipDescription, index: Int): String? = try {
        val count = description.mimeTypeCount
        if (count <= 0) null else description.getMimeType(index.coerceIn(0, count - 1))
    } catch (_: Throwable) {
        null
    }
}

/** Reads a shared or clipboard `content://` image stream without buffering past [maxBytes]. */
suspend fun readContentUriBounded(
    context: Context,
    uriString: String,
    maxBytes: Long,
): BoundedReadResult {
    if (!ContentUriPolicy.isSupported(uriString)) {
        return BoundedReadResult.Failed("不支持的图片地址")
    }
    val appContext = context.applicationContext
    val uri = try {
        Uri.parse(uriString)
    } catch (_: Throwable) {
        return BoundedReadResult.Failed("图片地址无效")
    }
    return withContext(Dispatchers.IO) {
        try {
            val stream = appContext.contentResolver.openInputStream(uri)
                ?: return@withContext BoundedReadResult.Failed("无法打开图片内容")
            stream.use { BoundedRead.read(it, maxBytes) }
        } catch (e: CancellationException) {
            throw e
        } catch (_: SecurityException) {
            BoundedReadResult.Failed("没有读取该图片的权限")
        } catch (_: FileNotFoundException) {
            BoundedReadResult.Failed("图片内容不可用或已失效")
        } catch (_: IOException) {
            BoundedReadResult.Failed("读取图片失败")
        } catch (_: Throwable) {
            BoundedReadResult.Failed("读取图片失败")
        }
    }
}

sealed interface ClipboardCaptureOutcome {
    data object Empty : ClipboardCaptureOutcome
    data object Sensitive : ClipboardCaptureOutcome
    data object SelfWrite : ClipboardCaptureOutcome
    data object Duplicate : ClipboardCaptureOutcome
    data object UnsupportedContent : ClipboardCaptureOutcome
    data class Written(val relativePath: String, val image: Boolean) : ClipboardCaptureOutcome
    data class SkippedPinned(val existingRelativePath: String) : ClipboardCaptureOutcome
    data class TooLarge(val image: Boolean, val maxBytes: Long) : ClipboardCaptureOutcome
    data class Failed(val message: String) : ClipboardCaptureOutcome
}

/**
 * Shared capture path for channels 1 and 2. Reads are bounded by the core's configured limits;
 * persistence happens only through [FoldclipRepository.writeTextClip]/[writeImageClip].
 */
object ClipboardCapturePipeline {
    suspend fun captureClipboardContent(
        context: Context,
        content: ClipboardContent,
        repository: FoldclipRepository,
    ): ClipboardCaptureOutcome {
        val appContext = context.applicationContext
        return when (content) {
            ClipboardContent.Empty -> ClipboardCaptureOutcome.Empty
            ClipboardContent.Sensitive -> ClipboardCaptureOutcome.Sensitive
            ClipboardContent.Unsupported -> ClipboardCaptureOutcome.UnsupportedContent
            is ClipboardContent.Failed -> ClipboardCaptureOutcome.Failed(content.message)
            is ClipboardContent.Text -> captureText(content.text, repository)
            is ClipboardContent.Image -> captureImage(appContext, content.uri, repository)
        }
    }

    suspend fun loadLimits(repository: FoldclipRepository): CaptureLimits = when (val result = repository.config()) {
        is CoreResult.Ok -> CaptureLimits.fromMegabytes(
            maxTextMb = result.value.config.history.maxTextSizeMb,
            maxImageMb = result.value.config.history.maxImageSizeMb,
        )

        else -> CaptureLimits.DEFAULT
    }

    suspend fun captureText(text: String, repository: FoldclipRepository): ClipboardCaptureOutcome {
        val limits = loadLimits(repository)
        if (!ClipboardLimits.fitsText(text, limits.maxTextBytes)) {
            return ClipboardCaptureOutcome.TooLarge(image = false, maxBytes = limits.maxTextBytes)
        }
        val guard = ClipboardCaptureRegistry.guard
        val fingerprint = ClipboardFingerprint.text(text)
        return when (guard.claim(fingerprint)) {
            CaptureClaim.SELF_WRITE -> ClipboardCaptureOutcome.SelfWrite
            CaptureClaim.DUPLICATE -> ClipboardCaptureOutcome.Duplicate
            CaptureClaim.NEW -> when (val result = repository.writeTextClip(text)) {
                is CoreResult.Ok -> outcomeOf(result.value, image = false)
                is CoreResult.Failed -> {
                    guard.release(fingerprint)
                    ClipboardCaptureOutcome.Failed(result.message)
                }

                CoreResult.Unavailable -> {
                    guard.release(fingerprint)
                    ClipboardCaptureOutcome.Failed("Sync Folder 尚未打开")
                }
            }
        }
    }

    suspend fun captureImage(
        context: Context,
        uri: Uri,
        repository: FoldclipRepository,
    ): ClipboardCaptureOutcome {
        val limits = loadLimits(repository)
        return captureImageWithLimit(context.applicationContext, uri, repository, limits.maxImageBytes)
    }

    suspend fun captureImageWithLimit(
        context: Context,
        uri: Uri,
        repository: FoldclipRepository,
        maxImageBytes: Long,
    ): ClipboardCaptureOutcome {
        val uriString = uri.toString()
        if (!ContentUriPolicy.isSupported(uriString)) return ClipboardCaptureOutcome.UnsupportedContent
        val guard = ClipboardCaptureRegistry.guard
        val uriFingerprint = ClipboardFingerprint.imageUri(uriString)
        if (guard.isSelfWrite(uriFingerprint)) return ClipboardCaptureOutcome.SelfWrite

        return when (val read = readContentUriBounded(context, uriString, maxImageBytes)) {
            is BoundedReadResult.TooLarge -> ClipboardCaptureOutcome.TooLarge(image = true, maxBytes = maxImageBytes)
            is BoundedReadResult.Failed -> ClipboardCaptureOutcome.Failed(read.message)
            is BoundedReadResult.Ok -> storeImage(read.bytes, repository)
        }
    }

    /**
     * Captures an image already opened by the Shizuku UserService. Takes ownership of [descriptor]
     * and always closes it; bytes still pass through the same bounded read, fingerprint guard, and
     * [FoldclipRepository.writeImageClip] path as channel 1.
     */
    suspend fun captureImageFd(
        uriString: String,
        mimeType: String?,
        descriptor: ParcelFileDescriptor,
        repository: FoldclipRepository,
    ): ClipboardCaptureOutcome {
        val limits = loadLimits(repository)
        return try {
            val normalizedMime = mimeType?.trim()?.lowercase(Locale.ROOT)?.takeIf { it.isNotEmpty() }
            val supported = ContentUriPolicy.isSupported(uriString) &&
                (normalizedMime == null || normalizedMime.startsWith("image/"))
            if (!supported) return ClipboardCaptureOutcome.UnsupportedContent
            val guard = ClipboardCaptureRegistry.guard
            if (guard.isSelfWrite(ClipboardFingerprint.imageUri(uriString))) {
                return ClipboardCaptureOutcome.SelfWrite
            }
            val read = withContext(Dispatchers.IO) {
                try {
                    ParcelFileDescriptor.AutoCloseInputStream(descriptor).use { stream ->
                        BoundedRead.read(stream, limits.maxImageBytes)
                    }
                } catch (e: CancellationException) {
                    throw e
                } catch (_: Throwable) {
                    BoundedReadResult.Failed("读取图片失败")
                }
            }
            when (read) {
                is BoundedReadResult.TooLarge -> ClipboardCaptureOutcome.TooLarge(image = true, maxBytes = limits.maxImageBytes)
                is BoundedReadResult.Failed -> ClipboardCaptureOutcome.Failed(read.message)
                is BoundedReadResult.Ok -> storeImage(read.bytes, repository)
            }
        } catch (e: CancellationException) {
            throw e
        } catch (_: Throwable) {
            ClipboardCaptureOutcome.Failed("读取图片失败")
        } finally {
            runCatching { descriptor.close() }
        }
    }

    private suspend fun storeImage(bytes: ByteArray, repository: FoldclipRepository): ClipboardCaptureOutcome {
        val guard = ClipboardCaptureRegistry.guard
        val fingerprint = ClipboardFingerprint.image(bytes)
        return when (guard.claim(fingerprint)) {
            CaptureClaim.SELF_WRITE -> ClipboardCaptureOutcome.SelfWrite
            CaptureClaim.DUPLICATE -> ClipboardCaptureOutcome.Duplicate
            CaptureClaim.NEW -> when (val result = repository.writeImageClip(bytes)) {
                is CoreResult.Ok -> outcomeOf(result.value, image = true)
                is CoreResult.Failed -> {
                    guard.release(fingerprint)
                    ClipboardCaptureOutcome.Failed(result.message)
                }

                CoreResult.Unavailable -> {
                    guard.release(fingerprint)
                    ClipboardCaptureOutcome.Failed("Sync Folder 尚未打开")
                }
            }
        }
    }

    private fun outcomeOf(outcome: ClipWriteOutcome, image: Boolean): ClipboardCaptureOutcome = when (outcome) {
        is ClipWriteOutcome.Written -> ClipboardCaptureOutcome.Written(outcome.v1.relativePath, image)
        is ClipWriteOutcome.SkippedPinned -> ClipboardCaptureOutcome.SkippedPinned(outcome.existingRelativePath)
    }
}
