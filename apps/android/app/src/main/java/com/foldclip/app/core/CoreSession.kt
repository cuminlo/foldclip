package com.foldclip.app.core

import uniffi.foldclip_ffi.ClipSummary
import uniffi.foldclip_ffi.ClipWriteOutcome
import uniffi.foldclip_ffi.ConfigSnapshot
import uniffi.foldclip_ffi.CoreEngine
import uniffi.foldclip_ffi.CoreEventListener
import uniffi.foldclip_ffi.CreateSnippetGroupRequest
import uniffi.foldclip_ffi.CreateSnippetRequest
import uniffi.foldclip_ffi.HistoryOverview
import uniffi.foldclip_ffi.MovedClip
import uniffi.foldclip_ffi.PromoteClipOutcome
import uniffi.foldclip_ffi.SearchResults
import uniffi.foldclip_ffi.SearchScope
import uniffi.foldclip_ffi.Snippet
import uniffi.foldclip_ffi.SnippetGroup
import uniffi.foldclip_ffi.SnippetGroupMove
import uniffi.foldclip_ffi.SnippetMove
import uniffi.foldclip_ffi.SnippetSummary
import uniffi.foldclip_ffi.SyncConfig
import uniffi.foldclip_ffi.SyncFolderStats
import uniffi.foldclip_ffi.UpdateSnippetGroupRequest
import uniffi.foldclip_ffi.UpdateSnippetRequest
import uniffi.foldclip_ffi.WriteClipOptions

/**
 * App-facing view of an open CoreEngine. Every method blocks on the Sync Folder and must run
 * off the main thread (see [CoreEngineRunner.call]); failures surface as [uniffi.foldclip_ffi.CoreException].
 */
interface CoreSession {
    val syncFolderPath: String
    val cacheDirPath: String
    fun close()

    fun historyOverview(): HistoryOverview
    fun foldGroupClips(groupIndex: UInt): List<ClipSummary>
    fun search(query: String, scope: SearchScope, limit: UInt): SearchResults
    fun loadClipText(path: String): String
    fun loadClipImage(path: String): ByteArray
    fun stats(): SyncFolderStats
    fun config(): ConfigSnapshot
    fun updateConfig(config: SyncConfig): ConfigSnapshot
    fun reconcile()
    fun requestReconcile()
    fun trimMemory()
    fun pinClip(path: String): MovedClip
    fun unpinClip(path: String): MovedClip
    fun deleteClip(path: String)
    fun promoteHistoryClip(path: String): PromoteClipOutcome
    fun writeTextClip(text: String, options: WriteClipOptions): ClipWriteOutcome
    fun writeImageClip(bytes: ByteArray, options: WriteClipOptions): ClipWriteOutcome

    fun listSnippetGroups(): List<SnippetGroup>
    fun listSnippets(): List<Snippet>
    fun listSnippetSummaries(): List<SnippetSummary>
    fun listEnabledSnippetSummaries(): List<SnippetSummary>
    fun readSnippet(path: String): Snippet
    fun createSnippetGroup(request: CreateSnippetGroupRequest): SnippetGroup
    fun updateSnippetGroup(groupId: String, request: UpdateSnippetGroupRequest): SnippetGroup
    fun deleteSnippetGroup(groupId: String)
    fun createSnippet(request: CreateSnippetRequest): Snippet
    fun updateSnippet(path: String, request: UpdateSnippetRequest): Snippet
    fun deleteSnippet(path: String)
    fun moveSnippet(request: SnippetMove)
    fun moveSnippetGroup(request: SnippetGroupMove)
}

fun interface CoreSessionOpener {
    fun open(
        syncFolderPath: String,
        cacheDirPath: String,
        listener: CoreEventListener,
    ): CoreSession
}

sealed interface CoreOpenResult {
    data class Opened(
        val syncFolderPath: String,
        val cacheDirPath: String,
        val coreVersion: String,
    ) : CoreOpenResult

    data class Failed(val message: String) : CoreOpenResult
}

/** Thin wrapper so the rest of the app never touches UniFFI backtick names. */
class NativeCoreSession(private val engine: CoreEngine) : CoreSession {
    override val syncFolderPath: String get() = engine.`syncFolderPath`()
    override val cacheDirPath: String get() = engine.`cacheDirPath`()
    override fun close() = engine.closeEngine()

    override fun historyOverview(): HistoryOverview = engine.`historyOverview`()
    override fun foldGroupClips(groupIndex: UInt): List<ClipSummary> = engine.`foldGroupClips`(groupIndex)
    override fun search(query: String, scope: SearchScope, limit: UInt): SearchResults = engine.`search`(query, scope, limit)
    override fun loadClipText(path: String): String = engine.`loadClipText`(path)
    override fun loadClipImage(path: String): ByteArray = engine.`loadClipImage`(path)
    override fun stats(): SyncFolderStats = engine.`stats`()
    override fun config(): ConfigSnapshot = engine.`config`()
    override fun updateConfig(config: SyncConfig): ConfigSnapshot = engine.`updateConfig`(config)
    override fun reconcile() = engine.`reconcile`()
    override fun requestReconcile() = engine.`requestReconcile`()
    override fun trimMemory() = engine.`trimMemory`()
    override fun pinClip(path: String): MovedClip = engine.`pinClip`(path)
    override fun unpinClip(path: String): MovedClip = engine.`unpinClip`(path)
    override fun deleteClip(path: String) = engine.`deleteClip`(path)
    override fun promoteHistoryClip(path: String): PromoteClipOutcome = engine.`promoteHistoryClip`(path)
    override fun writeTextClip(text: String, options: WriteClipOptions): ClipWriteOutcome =
        engine.`writeTextClip`(text, options)

    override fun writeImageClip(bytes: ByteArray, options: WriteClipOptions): ClipWriteOutcome =
        engine.`writeImageClip`(bytes, options)

    override fun listSnippetGroups(): List<SnippetGroup> = engine.`listSnippetGroups`()
    override fun listSnippets(): List<Snippet> = engine.`listSnippets`()
    override fun listSnippetSummaries(): List<SnippetSummary> = engine.`listSnippetSummaries`()
    override fun listEnabledSnippetSummaries(): List<SnippetSummary> = engine.`listEnabledSnippetSummaries`()
    override fun readSnippet(path: String): Snippet = engine.`readSnippet`(path)
    override fun createSnippetGroup(request: CreateSnippetGroupRequest): SnippetGroup = engine.`createSnippetGroup`(request)
    override fun updateSnippetGroup(groupId: String, request: UpdateSnippetGroupRequest): SnippetGroup =
        engine.`updateSnippetGroup`(groupId, request)

    override fun deleteSnippetGroup(groupId: String) = engine.`deleteSnippetGroup`(groupId)
    override fun createSnippet(request: CreateSnippetRequest): Snippet = engine.`createSnippet`(request)
    override fun updateSnippet(path: String, request: UpdateSnippetRequest): Snippet = engine.`updateSnippet`(path, request)
    override fun deleteSnippet(path: String) = engine.`deleteSnippet`(path)
    override fun moveSnippet(request: SnippetMove) = engine.`moveSnippet`(request)
    override fun moveSnippetGroup(request: SnippetGroupMove) = engine.`moveSnippetGroup`(request)
}
