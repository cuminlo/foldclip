package com.foldclip.app.platform

import android.app.Application
import android.content.ComponentName
import android.content.ServiceConnection
import android.content.pm.ApplicationInfo
import android.content.pm.PackageManager
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.ParcelFileDescriptor
import com.foldclip.app.core.ShizukuClipboardEvent
import com.foldclip.app.core.ShizukuStateEvent
import com.foldclip.app.core.ShizukuStateReducer
import com.foldclip.app.core.ShizukuRuntimeState
import com.foldclip.app.shizuku.IShizukuClipboardCallback
import com.foldclip.app.shizuku.IShizukuClipboardService
import com.foldclip.app.shizuku.ShizukuClipboardUserService
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import rikka.shizuku.Shizuku

/**
 * Owns the optional Shizuku background clipboard listener. Every Shizuku/Binder call is wrapped
 * so a missing Shizuku install, dead binder, denied permission, Android 16 restriction, or custom
 * ROM failure degrades silently into [ShizukuRuntimeState.degradedReason] and leaves channels 1-3
 * untouched. The AIDL UserService only forwards clipboard payloads; all filtering and persistence
 * stay in the app process.
 */
class ShizukuClipboardManager(
    private val app: Application,
    private val onClipboardEvent: (ShizukuClipboardEvent, ParcelFileDescriptor?) -> Boolean,
) {
    private val mainLooper = Looper.getMainLooper()
    private val handler = Handler(mainLooper)
    private val _state = MutableStateFlow(ShizukuRuntimeState())
    val state: StateFlow<ShizukuRuntimeState> = _state.asStateFlow()

    private var enabled = false
    private var closed = false
    private var coreListenersAttached = false
    private var permissionListenerAttached = false

    private var boundService: IShizukuClipboardService? = null
    private var pendingConnection: ServiceConnection? = null
    private var bindingInProgress = false
    private var requestId = 0

    private val userServiceArgs = Shizuku.UserServiceArgs(
        ComponentName(app.packageName, ShizukuClipboardUserService::class.java.name),
    )
        .daemon(false)
        .processNameSuffix("clipboard")
        .tag(USER_SERVICE_TAG)
        .debuggable(app.applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE != 0)
        .version(USER_SERVICE_VERSION)

    private val callback = object : IShizukuClipboardCallback.Stub() {
        override fun onClipboardEvent(
            sourcePackage: String?,
            sensitive: Boolean,
            text: String?,
            imageUri: String?,
            imageMimeType: String?,
            imageFd: ParcelFileDescriptor?,
        ) {
            val event = ShizukuClipboardEvent(
                sourcePackage = sourcePackage,
                sensitive = sensitive,
                text = text,
                imageUri = imageUri,
                imageMimeType = imageMimeType,
            )
            val posted = handler.post {
                if (closed) {
                    closeQuietly(imageFd)
                    return@post
                }
                val accepted = try {
                    this@ShizukuClipboardManager.onClipboardEvent(event, imageFd)
                } catch (_: Throwable) {
                    false
                }
                if (!accepted) closeQuietly(imageFd)
            }
            if (!posted) closeQuietly(imageFd)
        }

        override fun onClipboardError(message: String?) {
            onMain {
                if (enabled && !closed) {
                    val detail = message?.trim().orEmpty().ifEmpty { "未知错误" }
                    degrade("Shizuku 剪贴板监听异常：$detail")
                }
            }
        }
    }

    private val binderReceivedListener = Shizuku.OnBinderReceivedListener {
        onMain { if (enabled && !closed) refreshOnMain() }
    }

    private val binderDeadListener = Shizuku.OnBinderDeadListener {
        onMain { if (enabled && !closed) handleBinderDeadOnMain() }
    }

    private val permissionResultListener = Shizuku.OnRequestPermissionResultListener { _, grantResult ->
        onMain {
            if (!enabled || closed) return@onMain
            try {
                if (grantResult == PackageManager.PERMISSION_GRANTED) {
                    update(ShizukuStateEvent.PermissionChanged(true))
                    ensureListeningOnMain()
                } else {
                    stopListening()
                    update(ShizukuStateEvent.PermissionChanged(false))
                }
            } catch (t: Throwable) {
                degrade("处理 Shizuku 授权结果失败：${reason(t)}")
            }
        }
    }

    /** Applies the persisted preference; disabling detaches every listener and unbinds the service. */
    fun setEnabled(enabled: Boolean) {
        onMain { setEnabledOnMain(enabled) }
    }

    /** Re-reads install/binder/permission state; called when Settings becomes visible or on resume. */
    fun refresh() {
        onMain { if (enabled && !closed) refreshOnMain() }
    }

    /** One-tap permission request; Shizuku itself owns the grant UI. */
    fun requestPermission() {
        onMain {
            if (!enabled || closed) return@onMain
            refreshOnMain()
            val current = _state.value
            if (!current.installed || !current.binderRunning) return@onMain
            attachPermissionResultListenerIfNeeded()
            try {
                if (Shizuku.checkSelfPermission() == PackageManager.PERMISSION_GRANTED) {
                    update(ShizukuStateEvent.PermissionChanged(true))
                    ensureListeningOnMain()
                } else {
                    Shizuku.requestPermission(PERMISSION_REQUEST_CODE)
                }
            } catch (t: Throwable) {
                degrade("发起 Shizuku 授权失败：${reason(t)}")
            }
        }
    }

    /** Manual reconnect: clears a degraded state, unbinds stale services, and tries again. */
    fun reconnect() {
        onMain {
            if (!enabled || closed) return@onMain
            stopListening()
            update(ShizukuStateEvent.Degraded(null))
            refreshOnMain()
        }
    }

    fun close() {
        onMain {
            if (closed) return@onMain
            closed = true
            enabled = false
            stopListening()
            detachCoreListeners()
            update(ShizukuStateEvent.EnabledChanged(false))
            handler.removeCallbacksAndMessages(null)
        }
    }

    private fun setEnabledOnMain(value: Boolean) {
        if (closed) return
        if (enabled == value) {
            if (value) refreshOnMain()
            return
        }
        enabled = value
        update(ShizukuStateEvent.EnabledChanged(value))
        if (!value) {
            stopListening()
            detachCoreListeners()
        } else {
            refreshOnMain()
        }
    }

    private fun refreshOnMain() {
        if (!enabled || closed) return
        val installed = isInstalledQuietly()
        if (!installed) {
            update(ShizukuStateEvent.BinderStateChanged(installed = false, binderRunning = false))
            stopListening()
            detachCoreListeners()
            return
        }
        attachCoreListenersIfNeeded()
        if (!coreListenersAttached) return

        val running = try {
            Shizuku.pingBinder()
        } catch (t: Throwable) {
            update(ShizukuStateEvent.BinderStateChanged(installed = true, binderRunning = false))
            degrade("检查 Shizuku 服务失败：${reason(t)}")
            return
        }
        update(ShizukuStateEvent.BinderStateChanged(installed = true, binderRunning = running))
        if (!running) {
            stopListening()
            return
        }

        val preV11 = try {
            Shizuku.isPreV11()
        } catch (_: Throwable) {
            false
        }
        if (preV11) {
            degrade("Shizuku 版本过旧，需要 v11 及以上")
            return
        }

        val granted = try {
            Shizuku.checkSelfPermission() == PackageManager.PERMISSION_GRANTED
        } catch (t: Throwable) {
            update(ShizukuStateEvent.PermissionChanged(false))
            degrade("读取 Shizuku 授权状态失败：${reason(t)}")
            return
        }
        update(ShizukuStateEvent.PermissionChanged(granted))
        if (!granted) {
            stopListening()
            return
        }
        if (_state.value.degradedReason == null) {
            ensureListeningOnMain()
        }
    }

    private fun handleBinderDeadOnMain() {
        stopListening()
        update(
            ShizukuStateEvent.BinderStateChanged(
                installed = isInstalledQuietly(),
                binderRunning = false,
            ),
        )
    }

    private fun attachCoreListenersIfNeeded() {
        if (coreListenersAttached) return
        try {
            Shizuku.addBinderReceivedListener(binderReceivedListener)
            Shizuku.addBinderDeadListener(binderDeadListener)
            coreListenersAttached = true
        } catch (t: Throwable) {
            runCatching { Shizuku.removeBinderReceivedListener(binderReceivedListener) }
            runCatching { Shizuku.removeBinderDeadListener(binderDeadListener) }
            degrade("注册 Shizuku 状态监听失败：${reason(t)}")
        }
    }

    private fun detachCoreListeners() {
        if (permissionListenerAttached) {
            runCatching { Shizuku.removeRequestPermissionResultListener(permissionResultListener) }
            permissionListenerAttached = false
        }
        if (!coreListenersAttached) return
        runCatching { Shizuku.removeBinderReceivedListener(binderReceivedListener) }
        runCatching { Shizuku.removeBinderDeadListener(binderDeadListener) }
        coreListenersAttached = false
    }

    private fun attachPermissionResultListenerIfNeeded() {
        if (permissionListenerAttached) return
        try {
            Shizuku.addRequestPermissionResultListener(permissionResultListener)
            permissionListenerAttached = true
        } catch (t: Throwable) {
            degrade("注册 Shizuku 授权监听失败：${reason(t)}")
        }
    }

    private fun ensureListeningOnMain() {
        if (!enabled || closed) return
        val current = _state.value
        if (!current.installed || !current.binderRunning || !current.permissionGranted) return
        if (current.degradedReason != null) return
        if (boundService != null || bindingInProgress) return

        val id = ++requestId
        bindingInProgress = true
        lateinit var connection: ServiceConnection
        connection = object : ServiceConnection {
            override fun onServiceConnected(name: ComponentName?, service: IBinder?) {
                onMain { handleServiceConnectedOnMain(id, service, connection) }
            }

            override fun onServiceDisconnected(name: ComponentName?) {
                onMain { handleServiceDisconnectedOnMain(id) }
            }

            override fun onBindingDied(name: ComponentName?) {
                onMain { handleServiceDisconnectedOnMain(id, "Shizuku 剪贴板服务绑定已失效") }
            }

            override fun onNullBinding(name: ComponentName?) {
                onMain { handleBindingFailedOnMain(id, "Shizuku 剪贴板服务返回空绑定") }
            }
        }
        pendingConnection = connection
        try {
            Shizuku.bindUserService(userServiceArgs, connection)
        } catch (t: Throwable) {
            if (id == requestId) {
                requestId++
                bindingInProgress = false
                pendingConnection = null
                runCatching { Shizuku.unbindUserService(userServiceArgs, connection, true) }
                degrade("绑定 Shizuku UserService 失败：${reason(t)}")
            }
        }
    }

    private fun handleServiceConnectedOnMain(
        id: Int,
        binder: IBinder?,
        connection: ServiceConnection,
    ) {
        if (id != requestId || closed || !enabled) return
        bindingInProgress = false
        if (binder == null) {
            pendingConnection = null
            runCatching { Shizuku.unbindUserService(userServiceArgs, connection, true) }
            degrade("Shizuku UserService 返回空 Binder")
            return
        }
        val service = try {
            IShizukuClipboardService.Stub.asInterface(binder)
                ?: throw IllegalStateException("无法转换 Shizuku UserService Binder")
        } catch (t: Throwable) {
            pendingConnection = null
            runCatching { Shizuku.unbindUserService(userServiceArgs, connection, true) }
            degrade("获取 Shizuku UserService 失败：${reason(t)}")
            return
        }
        try {
            service.registerListener(callback)
            boundService = service
            update(ShizukuStateEvent.ListeningChanged(true))
        } catch (t: Throwable) {
            boundService = null
            pendingConnection = null
            runCatching { service.unregisterListener(callback) }
            runCatching { Shizuku.unbindUserService(userServiceArgs, connection, true) }
            degrade("注册 Shizuku 剪贴板监听失败：${reason(t)}")
        }
    }

    private fun handleServiceDisconnectedOnMain(id: Int, reason: String? = null) {
        if (id != requestId || closed) return
        if (reason == null && !enabled) return
        degrade(reason ?: "Shizuku 剪贴板服务连接已断开")
    }

    private fun handleBindingFailedOnMain(id: Int, message: String) {
        if (id != requestId || closed) return
        bindingInProgress = false
        val connection = pendingConnection
        pendingConnection = null
        if (connection != null) {
            runCatching { Shizuku.unbindUserService(userServiceArgs, connection, true) }
        }
        degrade(message)
    }

    private fun stopListening() {
        requestId++
        bindingInProgress = false
        val service = boundService
        boundService = null
        val connection = pendingConnection
        pendingConnection = null
        if (service != null) {
            runCatching { service.unregisterListener(callback) }
        }
        if (connection != null) {
            runCatching { Shizuku.unbindUserService(userServiceArgs, connection, true) }
        }
        if (_state.value.listening) update(ShizukuStateEvent.ListeningChanged(false))
    }

    private fun degrade(message: String) {
        stopListening()
        update(ShizukuStateEvent.Degraded(message))
    }

    private fun update(event: ShizukuStateEvent) {
        _state.value = ShizukuStateReducer.reduce(_state.value, event)
    }

    private fun isInstalledQuietly(): Boolean = try {
        @Suppress("DEPRECATION")
        app.packageManager.getPackageInfo(SHIZUKU_PACKAGE, 0)
        true
    } catch (_: PackageManager.NameNotFoundException) {
        false
    } catch (_: Throwable) {
        false
    }

    private fun onMain(block: () -> Unit) {
        if (Looper.myLooper() == mainLooper) block() else handler.post(block)
    }

    private fun reason(t: Throwable): String {
        val detail = t.message?.trim().orEmpty()
        return if (detail.isEmpty()) t.javaClass.simpleName else "${t.javaClass.simpleName}: $detail"
    }

    private fun closeQuietly(fd: ParcelFileDescriptor?) {
        if (fd == null) return
        runCatching { fd.close() }
    }

    private companion object {
        const val SHIZUKU_PACKAGE = "moe.shizuku.privileged.api"
        const val USER_SERVICE_TAG = "foldclip-clipboard"
        const val USER_SERVICE_VERSION = 1
        const val PERMISSION_REQUEST_CODE = 4107
    }
}
