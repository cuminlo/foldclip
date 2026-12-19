package com.foldclip.app.platform

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.core.content.FileProvider
import com.foldclip.app.core.ClipboardCaptureRegistry
import com.foldclip.app.core.ClipboardFingerprint
import com.foldclip.app.core.ImageFiles
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File

/** Clipboard writes; callers run these off the main thread only when the payload is large. */
object ClipboardWriter {
    fun copyText(context: Context, text: String) {
        clipboard(context).setPrimaryClip(ClipData.newPlainText(LABEL, text))
        ClipboardCaptureRegistry.guard.recordSelfWrite(ClipboardFingerprint.text(text))
    }

    fun copyImage(context: Context, uri: Uri, bytes: ByteArray? = null) {
        clipboard(context).setPrimaryClip(ClipData.newUri(context.contentResolver, LABEL, uri))
        val fingerprints = buildList {
            add(ClipboardFingerprint.imageUri(uri.toString()))
            if (bytes != null) add(ClipboardFingerprint.image(bytes))
        }
        ClipboardCaptureRegistry.guard.recordSelfWrite(*fingerprints.toTypedArray())
    }

    private fun clipboard(context: Context): ClipboardManager = context.getSystemService(ClipboardManager::class.java)

    private const val LABEL = "Foldclip"
}

data class ShareUri(val uri: Uri, val mime: String)

/** ACTION_SEND intents; image URIs are FileProvider content URIs with read permission granted to the receiver. */
object Sharing {
    fun shareText(text: String): Intent = Intent(Intent.ACTION_SEND).apply {
        type = "text/plain"
        putExtra(Intent.EXTRA_TEXT, text)
    }

    fun shareImage(share: ShareUri): Intent = Intent(Intent.ACTION_SEND).apply {
        type = share.mime
        putExtra(Intent.EXTRA_STREAM, share.uri)
        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    }
}

/** Writes image bytes into `cacheDir/share/`, the only directory the manifest FileProvider exposes. */
class ShareFiles(private val context: Context) {
    suspend fun writeImage(relativePath: String, bytes: ByteArray): ShareUri = withContext(Dispatchers.IO) {
        val dir = File(context.cacheDir, SHARE_DIR).apply { mkdirs() }
        val file = File(dir, ImageFiles.fileName(relativePath))
        file.writeBytes(bytes)
        ShareUri(
            uri = FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", file),
            mime = ImageFiles.mimeFor(relativePath),
        )
    }

    private companion object {
        const val SHARE_DIR = "share"
    }
}
