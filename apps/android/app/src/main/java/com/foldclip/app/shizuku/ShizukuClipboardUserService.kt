package com.foldclip.app.shizuku

import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.net.Uri
import android.os.Handler
import android.os.HandlerThread
import android.os.ParcelFileDescriptor
import java.util.Locale

/**
 * Shizuku UserService that runs as shell/root and reports raw clipboard changes to the app.
 * It performs no storage or persistence work; every event and failure is delivered to the
 * main process, where the unified capture pipeline and local filters handle it.
 */
class ShizukuClipboardUserService(private val context: Context) : IShizukuClipboardService.Stub() {
    private val workerThread = HandlerThread("foldclip-shizuku-clipboard").apply { start() }
    private val handler = Handler(workerThread.looper)
    private var callback: IShizukuClipboardCallback? = null
    private var clipboardManager: ClipboardManager? = null

    @Volatile
    private var listening = false

    private val clipListener = ClipboardManager.OnPrimaryClipChangedListener {
        emitCurrentClip()
    }

    override fun registerListener(callback: IShizukuClipboardCallback?) {
        if (callback == null) return
        handler.post {
            this.callback = callback
            if (listening) return@post
            try {
                val manager = clipboardManager
                    ?: (context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager)
                        ?.also { clipboardManager = it }
                    ?: throw IllegalStateException("系统剪贴板服务不可用")
                manager.addPrimaryClipChangedListener(clipListener)
                listening = true
            } catch (t: Throwable) {
                reportError("无法监听系统剪贴板：${describe(t)}")
            }
        }
    }

    override fun unregisterListener(callback: IShizukuClipboardCallback?) {
        handler.post { stopListening() }
    }

    override fun isListening(): Boolean = listening

    /** Reserved Shizuku transaction: clean up and terminate this user service process. */
    override fun destroy() {
        handler.post {
            stopListening()
            workerThread.quitSafely()
            System.exit(0)
        }
    }

    private fun stopListening() {
        if (listening) {
            try {
                clipboardManager?.removePrimaryClipChangedListener(clipListener)
            } catch (_: Throwable) {
            }
            listening = false
        }
        callback = null
    }

    private fun emitCurrentClip() {
        val currentCallback = callback ?: return
        try {
            val manager = clipboardManager ?: return
            val clip = manager.primaryClip ?: return
            val description = clip.description ?: return
            val sourcePackage = readSourcePackage(manager)

            if (isSensitive(description)) {
                // Never touch item payloads for sensitive clips.
                deliver(currentCallback, sourcePackage, sensitive = true)
                return
            }

            var imageUri: String? = null
            var imageMimeType: String? = null
            val count = clip.itemCount
            for (index in 0 until count) {
                val item = try {
                    clip.getItemAt(index)
                } catch (_: Throwable) {
                    null
                } ?: continue
                val text = try {
                    item.text?.toString()
                } catch (_: Throwable) {
                    null
                }
                if (!text.isNullOrBlank()) {
                    deliver(currentCallback, sourcePackage, text = text)
                    return
                }
                if (imageUri == null) {
                    val uri = try {
                        item.uri?.toString()
                    } catch (_: Throwable) {
                        null
                    }
                    if (isSupportedContentUri(uri)) {
                        val mime = resolveMime(description, index, uri!!)
                        val imageLike = mime == null || mime == "*/*" || mime.startsWith("image/")
                        if (imageLike) {
                            imageUri = uri
                            imageMimeType = mime?.takeIf { it.startsWith("image/") }
                        }
                    }
                }
            }

            if (imageUri != null) {
                val fd = openImageFd(imageUri)
                deliver(
                    currentCallback,
                    sourcePackage,
                    imageUri = imageUri,
                    imageMimeType = imageMimeType,
                    imageFd = fd,
                )
            } else {
                deliver(currentCallback, sourcePackage)
            }
        } catch (t: Throwable) {
            reportError("读取系统剪贴板失败：${describe(t)}")
        }
    }

    private fun deliver(
        callback: IShizukuClipboardCallback,
        sourcePackage: String?,
        sensitive: Boolean = false,
        text: String? = null,
        imageUri: String? = null,
        imageMimeType: String? = null,
        imageFd: ParcelFileDescriptor? = null,
    ) {
        try {
            callback.onClipboardEvent(
                sourcePackage,
                sensitive,
                text,
                imageUri,
                imageMimeType,
                imageFd,
            )
        } catch (t: Throwable) {
            try {
                callback.onClipboardError("发送剪贴板事件失败：${describe(t)}")
            } catch (_: Throwable) {
            }
        } finally {
            try {
                imageFd?.close()
            } catch (_: Throwable) {
            }
        }
    }

    private fun reportError(message: String) {
        try {
            callback?.onClipboardError(message)
        } catch (_: Throwable) {
        }
    }

    private fun isSensitive(description: ClipDescription): Boolean = try {
        val extras = description.extras
        extras != null && extras.getBoolean(ClipDescription.EXTRA_IS_SENSITIVE, false)
    } catch (_: Throwable) {
        false
    }

    /** Best-effort source package lookup; hidden API or missing method silently degrades to null. */
    private fun readSourcePackage(manager: ClipboardManager): String? = try {
        val method = ClipboardManager::class.java.getMethod("getPrimaryClipSource")
        method.invoke(manager) as? String
    } catch (_: Throwable) {
        null
    }

    private fun resolveMime(description: ClipDescription, index: Int, uriString: String): String? {
        val declared = try {
            val count = description.mimeTypeCount
            if (count > 0) description.getMimeType(index.coerceIn(0, count - 1)) else null
        } catch (_: Throwable) {
            null
        }?.trim()?.lowercase(Locale.ROOT)?.takeIf { it.isNotEmpty() }
        if (declared != null && declared.startsWith("image/")) return declared

        val resolved = try {
            context.contentResolver.getType(Uri.parse(uriString))
        } catch (_: Throwable) {
            null
        }?.trim()?.lowercase(Locale.ROOT)?.takeIf { it.isNotEmpty() }
        return resolved ?: declared
    }

    private fun openImageFd(uriString: String): ParcelFileDescriptor? = try {
        context.contentResolver.openFileDescriptor(Uri.parse(uriString), "r")
    } catch (_: Throwable) {
        null
    }

    private fun isSupportedContentUri(raw: String?): Boolean {
        val value = raw ?: return false
        if (value.isEmpty() || value != value.trim()) return false
        if (!value.startsWith("content://")) return false
        if (value.any { it.isWhitespace() || it.isISOControl() }) return false
        val rest = value.substring("content://".length)
        if (rest.isEmpty() || rest.startsWith('/') || rest.startsWith('?') || rest.startsWith('#')) return false
        val authority = rest.substringBefore('/').substringBefore('?').substringBefore('#')
        return authority.isNotEmpty() && !authority.startsWith(':')
    }

    private fun describe(t: Throwable): String {
        val raw = t.message?.takeIf { it.isNotBlank() } ?: t.javaClass.simpleName
        return raw.lineSequence().firstOrNull()?.take(160)?.takeIf { it.isNotBlank() } ?: "未知错误"
    }
}
