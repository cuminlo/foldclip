package com.foldclip.app.core

import uniffi.foldclip_ffi.ClipWriteOutcome
import uniffi.foldclip_ffi.CreateSnippetGroupRequest
import uniffi.foldclip_ffi.CreateSnippetRequest
import uniffi.foldclip_ffi.OrderUpdate
import uniffi.foldclip_ffi.PromoteClipOutcome
import uniffi.foldclip_ffi.SearchScope
import uniffi.foldclip_ffi.SidecarOption
import uniffi.foldclip_ffi.Snippet
import uniffi.foldclip_ffi.SnippetGroup
import uniffi.foldclip_ffi.SnippetSummary
import uniffi.foldclip_ffi.SyncConfig
import uniffi.foldclip_ffi.UpdateSnippetGroupRequest
import uniffi.foldclip_ffi.UpdateSnippetRequest
import uniffi.foldclip_ffi.WriteClipOptions
import uniffi.foldclip_ffi.placeholderSnippetTitle

/** Text to put on the clipboard plus the path it was read from (which may have moved after promotion). */
data class TextForCopy(val text: String, val relativePath: String)

/**
 * Single entry point for every core call. All methods suspend and run the engine on the IO
 * dispatcher through [CoreEngineRunner.call]; the Sync Folder is never read by the app itself.
 */
class FoldclipRepository(
    private val runner: CoreEngineRunner,
    private val placeholderTitle: () -> String = { `placeholderSnippetTitle`() },
) {
    suspend fun historyOverview() = runner.call { it.historyOverview() }
    suspend fun foldGroupClips(groupIndex: UInt) = runner.call { it.foldGroupClips(groupIndex) }
    suspend fun search(query: String, scope: SearchScope = SearchScope.CLIPS_AND_SNIPPETS, limit: UInt = SEARCH_LIMIT) =
        runner.call { it.search(query, scope, limit) }
    suspend fun loadClipText(path: String) = runner.call { it.loadClipText(path) }
    suspend fun loadClipImage(path: String) = runner.call { it.loadClipImage(path) }
    suspend fun loadSnippetText(path: String) = runner.call { it.readSnippet(path).body }
    suspend fun readSnippet(path: String) = runner.call { it.readSnippet(path) }
    suspend fun stats() = runner.call { it.stats() }
    suspend fun config() = runner.call { it.config() }
    suspend fun updateConfig(config: SyncConfig) = runner.call { it.updateConfig(config) }
    suspend fun reconcile(): CoreResult<Unit> = runner.call { it.reconcile() }
    suspend fun trimMemory(): CoreResult<Unit> = runner.call { it.trimMemory() }
    suspend fun pinClip(path: String) = runner.call { it.pinClip(path) }
    suspend fun unpinClip(path: String) = runner.call { it.unpinClip(path) }
    suspend fun deleteClip(path: String): CoreResult<Unit> = runner.call { it.deleteClip(path) }

    /** Captures [text] through the core, which owns naming, dedup and replacement rules. */
    suspend fun writeTextClip(text: String): CoreResult<ClipWriteOutcome> = runner.call {
        it.writeTextClip(text, clipWriteOptions())
    }

    /** Captures encoded image [bytes] through the core, which owns naming, validation and dedup. */
    suspend fun writeImageClip(bytes: ByteArray): CoreResult<ClipWriteOutcome> = runner.call {
        it.writeImageClip(bytes, clipWriteOptions())
    }

    private fun clipWriteOptions(): WriteClipOptions =
        WriteClipOptions(createdAtMs = null, sidecar = SidecarOption.Disabled)

    /** Promotes the clip when [moveToTopOnPaste] is on, then reads the text from wherever it landed. */
    suspend fun textForCopy(path: String, moveToTopOnPaste: Boolean): CoreResult<TextForCopy> = runner.call { session ->
        val target = promote(session, path, moveToTopOnPaste)
        TextForCopy(session.loadClipText(target), target)
    }

    suspend fun imageForCopy(path: String, moveToTopOnPaste: Boolean): CoreResult<Pair<ByteArray, String>> = runner.call { session ->
        val target = promote(session, path, moveToTopOnPaste)
        Pair(session.loadClipImage(target), target)
    }

    private fun promote(session: CoreSession, path: String, moveToTopOnPaste: Boolean): String {
        if (!moveToTopOnPaste) return path
        return when (val outcome = session.promoteHistoryClip(path)) {
            is PromoteClipOutcome.Promoted -> outcome.v1.toRelativePath
            is PromoteClipOutcome.Skipped -> path
        }
    }

    suspend fun listSnippetGroups() = runner.call { it.listSnippetGroups() }
    suspend fun listSnippets() = runner.call { it.listSnippets() }
    suspend fun listEnabledSnippetSummaries() = runner.call { it.listEnabledSnippetSummaries() }

    suspend fun saveTextAsSnippet(path: String, groupId: String, title: String): CoreResult<Snippet> = runner.call { session ->
        val text = session.loadClipText(path)
        session.createSnippet(CreateSnippetRequest(groupId, resolvedTitle(title), text, null, true))
    }

    suspend fun createSnippet(groupId: String, title: String, body: String): CoreResult<Snippet> = runner.call {
        it.createSnippet(CreateSnippetRequest(groupId, resolvedTitle(title), body, null, true))
    }

    suspend fun updateSnippet(
        path: String,
        title: String?,
        body: String?,
        enabled: Boolean? = null,
        order: OrderUpdate = OrderUpdate.Keep,
    ): CoreResult<Snippet> = runner.call { it.updateSnippet(path, UpdateSnippetRequest(title, body, order, enabled)) }

    suspend fun deleteSnippet(path: String): CoreResult<Unit> = runner.call { it.deleteSnippet(path) }

    suspend fun applySnippetOrders(changes: List<OrderChange<SnippetSummary>>): CoreResult<Unit> = runner.call { session ->
        for (change in changes) {
            session.updateSnippet(change.item.relativePath, UpdateSnippetRequest(null, null, OrderUpdate.Set(change.order), null))
        }
    }

    suspend fun createSnippetGroup(name: String): CoreResult<SnippetGroup> = runner.call {
        it.createSnippetGroup(CreateSnippetGroupRequest(name, null, true))
    }

    suspend fun renameSnippetGroup(groupId: String, name: String): CoreResult<SnippetGroup> = runner.call {
        it.updateSnippetGroup(groupId, UpdateSnippetGroupRequest(name, OrderUpdate.Keep, null))
    }

    suspend fun setSnippetGroupEnabled(groupId: String, enabled: Boolean): CoreResult<SnippetGroup> = runner.call {
        it.updateSnippetGroup(groupId, UpdateSnippetGroupRequest(null, OrderUpdate.Keep, enabled))
    }

    suspend fun applyGroupOrders(changes: List<OrderChange<SnippetGroup>>): CoreResult<Unit> = runner.call { session ->
        for (change in changes) {
            session.updateSnippetGroup(change.item.id, UpdateSnippetGroupRequest(null, OrderUpdate.Set(change.order), null))
        }
    }

    suspend fun deleteSnippetGroup(groupId: String): CoreResult<Unit> = runner.call { it.deleteSnippetGroup(groupId) }

    private fun resolvedTitle(title: String): String = title.trim().ifEmpty { placeholderTitle().trim() }

    companion object {
        const val SEARCH_LIMIT: UInt = 50u
    }
}
