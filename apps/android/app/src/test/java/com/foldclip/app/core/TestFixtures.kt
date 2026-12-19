package com.foldclip.app.core

import uniffi.foldclip_ffi.ClipKind
import uniffi.foldclip_ffi.ClipSummary
import uniffi.foldclip_ffi.ClipWriteOutcome
import uniffi.foldclip_ffi.ClipZone
import uniffi.foldclip_ffi.ConfigSnapshot
import uniffi.foldclip_ffi.DisplayConfig
import uniffi.foldclip_ffi.CreateSnippetGroupRequest
import uniffi.foldclip_ffi.CreateSnippetRequest
import uniffi.foldclip_ffi.FoldGroup
import uniffi.foldclip_ffi.HistoryConfig
import uniffi.foldclip_ffi.HistoryOverview
import uniffi.foldclip_ffi.MovedClip
import uniffi.foldclip_ffi.PromoteClipOutcome
import uniffi.foldclip_ffi.PromoteSkipReason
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

/** Plain UniFFI records for JVM tests; constructing them never touches the native library. */
object TestFixtures {
    fun clip(
        id: String,
        zone: ClipZone = ClipZone.HISTORY,
        kind: ClipKind = ClipKind.TEXT,
        preview: String = "preview $id",
    ): ClipSummary = ClipSummary(
        id = id,
        zone = zone,
        kind = kind,
        hash = "hash-$id",
        createdAtMs = 1_000L,
        previewText = preview,
        byteSize = 16uL,
        relativePath = "2026/01/01/$id.md",
        sourceApp = null,
        sourceAppName = null,
        device = null,
        imageWidth = null,
        imageHeight = null,
        thumbnailPath = null,
        fileCount = null,
        firstFilePath = null,
    )

    fun snippetSummary(
        id: String,
        groupId: String = "work",
        title: String = "title $id",
        order: Int = Int.MAX_VALUE,
        enabled: Boolean = true,
        hasConflict: Boolean = false,
    ): SnippetSummary = SnippetSummary(
        id = id,
        groupId = groupId,
        groupName = "Work",
        title = title,
        order = order,
        enabled = enabled,
        relativePath = "snippets/$id.md",
        hasConflict = hasConflict,
    )

    fun snippet(
        id: String,
        groupId: String = "work",
        title: String = "title $id",
        body: String = "body $id",
        hasConflict: Boolean = false,
    ): Snippet = Snippet(snippetSummary(id, groupId, title, hasConflict = hasConflict), body)

    fun group(
        id: String,
        name: String = id,
        order: Int = 0,
        enabled: Boolean = true,
        snippetCount: UInt = 0u,
    ): SnippetGroup = SnippetGroup(
        id = id,
        name = name,
        dirName = id,
        order = order,
        enabled = enabled,
        snippetCount = snippetCount,
    )

    fun movedClip(from: String, to: String): MovedClip = MovedClip(
        fromRelativePath = from,
        toRelativePath = to,
        fromSidecarRelativePath = null,
        toSidecarRelativePath = null,
        zone = ClipZone.HISTORY,
        kind = ClipKind.TEXT,
        hash = "hash",
        createdAtMs = 1_000L,
        byteSize = 16uL,
    )

    fun overview(
        pinned: List<ClipSummary> = emptyList(),
        visible: List<ClipSummary> = emptyList(),
        foldGroups: List<FoldGroup> = emptyList(),
        totalHistoryCount: UInt = 0u,
    ): HistoryOverview = HistoryOverview(pinned, visible, foldGroups, totalHistoryCount)

    fun emptyConfig(): SyncConfig = SyncConfig(
        schema = 1u,
        history = HistoryConfig(100u, 30u, 10u, 10u, true),
        display = DisplayConfig(10u, 10u),
    )
}

/** CoreSession whose engine methods all throw; tests override only what they exercise. */
open class StubCoreSession(
    override val syncFolderPath: String = "/sync",
    override val cacheDirPath: String = "/cache",
) : CoreSession {
    override fun close() {}
    override fun historyOverview(): HistoryOverview = unused()
    override fun foldGroupClips(groupIndex: UInt): List<ClipSummary> = unused()
    override fun search(query: String, scope: SearchScope, limit: UInt): SearchResults = unused()
    override fun loadClipText(path: String): String = unused()
    override fun loadClipImage(path: String): ByteArray = unused()
    override fun stats(): SyncFolderStats = unused()
    override fun config(): ConfigSnapshot = unused()
    override fun updateConfig(config: SyncConfig): ConfigSnapshot = unused()
    override fun reconcile(): Unit = unused()
    override fun requestReconcile(): Unit = unused()
    override fun trimMemory(): Unit = unused()
    override fun pinClip(path: String): MovedClip = unused()
    override fun unpinClip(path: String): MovedClip = unused()
    override fun deleteClip(path: String): Unit = unused()
    override fun promoteHistoryClip(path: String): PromoteClipOutcome = unused()
    override fun writeTextClip(text: String, options: WriteClipOptions): ClipWriteOutcome = unused()
    override fun writeImageClip(bytes: ByteArray, options: WriteClipOptions): ClipWriteOutcome = unused()
    override fun listSnippetGroups(): List<SnippetGroup> = unused()
    override fun listSnippets(): List<Snippet> = unused()
    override fun listSnippetSummaries(): List<SnippetSummary> = unused()
    override fun listEnabledSnippetSummaries(): List<SnippetSummary> = unused()
    override fun readSnippet(path: String): Snippet = unused()
    override fun createSnippetGroup(request: CreateSnippetGroupRequest): SnippetGroup = unused()
    override fun updateSnippetGroup(groupId: String, request: UpdateSnippetGroupRequest): SnippetGroup = unused()
    override fun deleteSnippetGroup(groupId: String): Unit = unused()
    override fun createSnippet(request: CreateSnippetRequest): Snippet = unused()
    override fun updateSnippet(path: String, request: UpdateSnippetRequest): Snippet = unused()
    override fun deleteSnippet(path: String): Unit = unused()
    override fun moveSnippet(request: SnippetMove): Unit = unused()
    override fun moveSnippetGroup(request: SnippetGroupMove): Unit = unused()

    private fun unused(): Nothing = error("not exercised by this test")
}

/** Scriptable session for repository tests: records calls, answers promotion and text reads from maps. */
class FakeCoreSession : StubCoreSession() {
    val calls = mutableListOf<String>()
    val createSnippetRequests = mutableListOf<CreateSnippetRequest>()
    val updateSnippetRequests = mutableListOf<Pair<String, UpdateSnippetRequest>>()
    val updateGroupRequests = mutableListOf<Pair<String, UpdateSnippetGroupRequest>>()
    val snippetMoves = mutableListOf<SnippetMove>()
    val groupMoves = mutableListOf<SnippetGroupMove>()
    var promoteOutcome: (String) -> PromoteClipOutcome = { PromoteClipOutcome.Skipped(it, PromoteSkipReason.ALREADY_CURRENT) }
    val textByPath = mutableMapOf<String, String>()
    val snippetsByPath = mutableMapOf<String, Snippet>()

    override fun promoteHistoryClip(path: String): PromoteClipOutcome {
        calls += "promote:$path"
        return promoteOutcome(path)
    }

    override fun trimMemory() {
        calls += "trimMemory"
    }

    override fun loadClipText(path: String): String {
        calls += "loadText:$path"
        return textByPath[path] ?: error("no text for $path")
    }

    override fun readSnippet(path: String): Snippet {
        calls += "readSnippet:$path"
        return snippetsByPath[path] ?: error("no snippet for $path")
    }

    override fun createSnippet(request: CreateSnippetRequest): Snippet {
        createSnippetRequests += request
        return Snippet(TestFixtures.snippetSummary("new", request.groupId, request.title), request.body)
    }

    override fun updateSnippet(path: String, request: UpdateSnippetRequest): Snippet {
        updateSnippetRequests += path to request
        return Snippet(TestFixtures.snippetSummary("updated", title = request.title ?: "t"), "")
    }

    override fun updateSnippetGroup(groupId: String, request: UpdateSnippetGroupRequest): SnippetGroup {
        updateGroupRequests += groupId to request
        return TestFixtures.group(groupId, request.name ?: groupId)
    }

    override fun moveSnippet(request: SnippetMove) {
        snippetMoves += request
    }

    override fun moveSnippetGroup(request: SnippetGroupMove) {
        groupMoves += request
    }
}
