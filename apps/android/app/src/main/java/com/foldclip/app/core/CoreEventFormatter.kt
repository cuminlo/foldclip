package com.foldclip.app.core

import uniffi.foldclip_ffi.CoreEvent
import uniffi.foldclip_ffi.CoreException

/** Human-readable Chinese labels for events delivered by [CoreEventDispatcher]. */
object CoreEventFormatter {
    fun describe(event: CoreEvent): String = when (event) {
        is CoreEvent.HistoryChanged ->
            "History 已更新：新增 ${event.added}，更新 ${event.updated}，移除 ${event.removed}"
        is CoreEvent.PinnedChanged ->
            "Pinned 已更新：新增 ${event.added}，更新 ${event.updated}，移除 ${event.removed}"
        is CoreEvent.SnippetsChanged ->
            "Snippets 已更新：新增 ${event.added}，更新 ${event.updated}，移除 ${event.removed}"
        is CoreEvent.ConflictDetected ->
            "检测到冲突副本：${event.relativePath} · ${event.message}"
        is CoreEvent.ConfigWarning ->
            "配置提示（${event.`field`}）：${event.message}"
        is CoreEvent.SyncAutoCopyCandidate ->
            "同步候选条目：${event.relativePath} · ${event.kind}"
    }
}

/** Turn typed FFI failures into actionable messages without leaking stack traces to the UI. */
object CoreFailureFormatter {
    fun describe(error: Throwable): String = when (error) {
        is CoreException.Io -> "文件访问失败：${error.detail}"
        is CoreException.InvalidPath -> "路径无效：${error.detail}"
        is CoreException.InvalidConfig -> "配置无效：${error.detail}"
        is CoreException.InvalidImage -> "图片无法解码：${error.detail}"
        is CoreException.PayloadTooLarge ->
            "内容过大：${error.byteSize} 字节（上限 ${error.maxBytes} 字节）"
        is CoreException.InvalidTimestamp -> "时间戳无效：${error.valueMs}"
        is CoreException.NotFound -> "未找到：${error.detail}"
        is CoreException.AlreadyExists -> "已存在：${error.detail}"
        is CoreException.InvalidInput -> "输入无效：${error.detail}"
        is CoreException.InvalidUtf8 -> "文本编码无效（${error.path}）：${error.detail}"
        is CoreException.WriteVerificationFailed -> "写入校验失败：${error.path}"
        is CoreException.LocalCache -> "Local Cache 失败：${error.detail}"
        is CoreException.Serialization -> "序列化失败：${error.detail}"
        is CoreException -> error.message?.takeIf { it.isNotBlank() }
            ?: "Core 操作失败（${error::class.java.simpleName}）"
        else -> error.message?.takeIf { it.isNotBlank() }
            ?: "无法打开 Sync Folder（${error::class.java.simpleName}）"
    }
}
