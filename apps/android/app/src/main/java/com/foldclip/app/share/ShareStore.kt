package com.foldclip.app.share

import android.content.Context
import com.foldclip.app.core.CoreResult
import com.foldclip.app.core.FoldclipRepository
import com.foldclip.app.core.SharedImage
import com.foldclip.app.platform.BoundedReadResult
import com.foldclip.app.platform.ClipboardCapturePipeline
import com.foldclip.app.platform.readContentUriBounded
import uniffi.foldclip_ffi.ClipWriteOutcome

/** Outcome of persisting shared content through the core. */
sealed interface ShareStoreOutcome {
    data class HistorySaved(val saved: Int, val skippedPinned: Int) : ShareStoreOutcome
    data class SnippetSaved(val groupName: String?) : ShareStoreOutcome
    data class Failed(val message: String) : ShareStoreOutcome
}

/**
 * Persists shared text/images only through [FoldclipRepository]'s core write endpoints.
 * Core owns file naming, dedup and replacement; this layer only bounds reads and reports results.
 */
object ShareStore {
    private const val MIB = 1024L * 1024L

    suspend fun storeTextInHistory(repository: FoldclipRepository, text: String): ShareStoreOutcome =
        when (val result = repository.writeTextClip(text)) {
            is CoreResult.Ok -> when (val outcome = result.value) {
                is ClipWriteOutcome.Written -> ShareStoreOutcome.HistorySaved(saved = 1, skippedPinned = 0)
                is ClipWriteOutcome.SkippedPinned -> ShareStoreOutcome.HistorySaved(saved = 0, skippedPinned = 1)
            }

            is CoreResult.Failed -> ShareStoreOutcome.Failed(result.message)
            CoreResult.Unavailable -> ShareStoreOutcome.Failed("Sync Folder 尚未打开")
        }

    suspend fun storeImagesInHistory(
        context: Context,
        repository: FoldclipRepository,
        images: List<SharedImage>,
    ): ShareStoreOutcome {
        if (images.isEmpty()) return ShareStoreOutcome.Failed("没有可保存的图片")
        val limits = ClipboardCapturePipeline.loadLimits(repository)
        val appContext = context.applicationContext
        var saved = 0
        var skippedPinned = 0
        for (image in images) {
            val read = readContentUriBounded(appContext, image.uri, limits.maxImageBytes)
            when (read) {
                is BoundedReadResult.TooLarge -> {
                    val message = "图片超过大小限制（单张上限 ${formatBytes(read.maxBytes)}）"
                    return ShareStoreOutcome.Failed(withPartial(message, saved, skippedPinned))
                }

                is BoundedReadResult.Failed -> {
                    return ShareStoreOutcome.Failed(withPartial(read.message, saved, skippedPinned))
                }

                is BoundedReadResult.Ok -> when (val result = repository.writeImageClip(read.bytes)) {
                    is CoreResult.Ok -> when (result.value) {
                        is ClipWriteOutcome.Written -> saved += 1
                        is ClipWriteOutcome.SkippedPinned -> skippedPinned += 1
                    }

                    is CoreResult.Failed -> {
                        return ShareStoreOutcome.Failed(withPartial(result.message, saved, skippedPinned))
                    }

                    CoreResult.Unavailable -> {
                        return ShareStoreOutcome.Failed(withPartial("Sync Folder 尚未打开", saved, skippedPinned))
                    }
                }
            }
        }
        return ShareStoreOutcome.HistorySaved(saved = saved, skippedPinned = skippedPinned)
    }

    suspend fun storeSnippet(
        repository: FoldclipRepository,
        body: String,
        title: String,
        selectedGroupId: String?,
        newGroupName: String?,
    ): ShareStoreOutcome {
        val createGroupName = newGroupName?.trim().orEmpty()
        val targetGroupName: String?
        val groupId: String
        if (createGroupName.isNotEmpty()) {
            when (val created = repository.createSnippetGroup(createGroupName)) {
                is CoreResult.Ok -> {
                    groupId = created.value.id
                    targetGroupName = created.value.name
                }

                is CoreResult.Failed -> return ShareStoreOutcome.Failed(created.message)
                CoreResult.Unavailable -> return ShareStoreOutcome.Failed("Sync Folder 尚未打开")
            }
        } else {
            if (selectedGroupId.isNullOrBlank()) {
                return ShareStoreOutcome.Failed("请选择一个片段组或新建片段组")
            }
            groupId = selectedGroupId
            targetGroupName = null
        }

        return when (val result = repository.createSnippet(groupId, title, body)) {
            is CoreResult.Ok -> ShareStoreOutcome.SnippetSaved(targetGroupName)
            is CoreResult.Failed -> {
                val prefix = if (targetGroupName != null) "片段组已创建，但保存 Snippet 失败：" else ""
                ShareStoreOutcome.Failed(prefix + result.message)
            }

            CoreResult.Unavailable -> ShareStoreOutcome.Failed("Sync Folder 尚未打开")
        }
    }

    private fun withPartial(message: String, saved: Int, skippedPinned: Int): String {
        val processed = saved + skippedPinned
        if (processed <= 0) return message
        return "$message（已处理 $processed 张：新增 $saved 张，已固定跳过 $skippedPinned 张）"
    }

    private fun formatBytes(bytes: Long): String {
        if (bytes >= MIB && bytes % MIB == 0L) return "${bytes / MIB} MB"
        val mib = bytes.toDouble() / MIB.toDouble()
        return String.format(java.util.Locale.US, "%.1f MB", mib)
    }
}
