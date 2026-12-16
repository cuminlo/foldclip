import Foundation
import SQLite3

/// Errors surfaced while probing or importing a local Clipy database.
public enum ClipyImportError: LocalizedError, Equatable, Sendable {
    case databaseNotFound
    case authorizationRequired
    case snapshotFailed(String)
    case unreadableDatabase(String)
    case queryFailed(String)
    case noPendingImport

    public var errorDescription: String? {
        switch self {
        case .databaseNotFound:
            return "未找到 Clipy 数据文件 sqlite.db，请确认 Clipy 1.4 及以上版本已在本机使用过或手动选择数据库文件。"
        case .authorizationRequired:
            return "无法直接读取 Clipy 数据文件，请点击「从 Clipy 导入」并选择 sqlite.db 以授权访问。"
        case .snapshotFailed(let message):
            return "无法创建 Clipy 数据快照：\(message)"
        case .unreadableDatabase(let message):
            return "无法以只读方式打开 Clipy 数据库：\(message)"
        case .queryFailed(let message):
            return "读取 Clipy 数据库失败：\(message)"
        case .noPendingImport:
            return "没有待确认的 Clipy 导入。"
        }
    }
}

/// Preview shown before committing a Clipy import, including the retention limits that apply.
public struct ClipyImportPreview: Equatable, Sendable {
    public let sourceURL: URL
    public let historyEntries: Int
    public let snippetGroupCount: Int
    public let snippetCount: Int
    public let maxHistoryItems: UInt32
    public let maxHistoryAgeDays: UInt32

    public init(
        sourceURL: URL,
        historyEntries: Int,
        snippetGroupCount: Int,
        snippetCount: Int,
        maxHistoryItems: UInt32,
        maxHistoryAgeDays: UInt32
    ) {
        self.sourceURL = sourceURL
        self.historyEntries = historyEntries
        self.snippetGroupCount = snippetGroupCount
        self.snippetCount = snippetCount
        self.maxHistoryItems = maxHistoryItems
        self.maxHistoryAgeDays = maxHistoryAgeDays
    }
}

/// Outcome of a completed Clipy import.
public struct ClipyImportResult: Equatable, Sendable {
    public let report: ExternalImportReport
    /// Source history rows skipped before reaching the core because they had no supported text or image payload.
    public let skippedUnsupported: Int

    public init(report: ExternalImportReport, skippedUnsupported: Int) {
        self.report = report
        self.skippedUnsupported = skippedUnsupported
    }

    /// Unsupported source history rows plus payloads the core rejected as invalid.
    public var totalSkipped: Int {
        skippedUnsupported + Int(report.clipsSkipped) + Int(report.snippetsSkipped)
    }
}

/// Read-only adapter that snapshots Clipy's SQLite store, loads only the highest-priority BLOB
/// per history entry on demand, and streams converted `ExternalImportClip` and
/// `ExternalImportSnippetGroup` chunks into a core `ExternalImportSession`.
enum ClipyImporter {
    private static let maxSnippetGroupsPerChunk = 20

    struct DetectedDatabase: Equatable, Sendable {
        let url: URL
        let needsAuthorization: Bool
    }

    struct SourceSummary: Equatable, Sendable {
        let sourceURL: URL
        let historyEntries: Int
        let snippetGroupCount: Int
        let snippetCount: Int
    }

    struct StreamSummary: Equatable, Sendable {
        let skippedUnsupported: Int
    }

    struct HistoryRecord: Sendable {
        let id: String
        let createdAt: Int64?
        let updateAt: Int64?
        let deviceID: String?
    }

    struct SnippetFolderRecord: Sendable {
        let id: String
        let title: String
        let isEnabled: Bool
        let snippets: [SnippetRecord]
    }

    struct SnippetRecord: Sendable {
        let folderID: String
        let title: String
        let content: String
        let isEnabled: Bool
    }

    /// Standard Clipy 1.4+ database location (`Application Support/<bundle id>/sqlite.db`).
    static var defaultDatabaseURLs: [URL] {
        let home = FileManager.default.homeDirectoryForCurrentUser
        return [
            home.appendingPathComponent(
                "Library/Application Support/com.clipy-app.Clipy/sqlite.db",
                isDirectory: false
            )
        ]
    }

    /// Legacy Clipy 1.2.x Realm stores. Older builds used the app name `Clipy`, while some
    /// installations kept Realm data beside the newer `com.clipy-app.Clipy` SQLite database.
    static var defaultLegacyRealmURLs: [URL] {
        guard let applicationSupport = defaultDatabaseURLs.first?
            .deletingLastPathComponent()
            .deletingLastPathComponent()
        else {
            return []
        }
        return [
            applicationSupport.appendingPathComponent("Clipy/default.realm", isDirectory: false),
            applicationSupport.appendingPathComponent(
                "com.clipy-app.Clipy/default.realm",
                isDirectory: false
            ),
        ]
    }

    /// Returns the first existing regular database file, noting when it cannot be read directly.
    static func detectDatabase(in candidates: [URL]) -> DetectedDatabase? {
        let fileManager = FileManager.default
        guard
            let existing = candidates.first(where: { candidate in
                var isDirectory: ObjCBool = false
                return fileManager.fileExists(atPath: candidate.path, isDirectory: &isDirectory)
                    && !isDirectory.boolValue
            })
        else {
            return nil
        }
        return DetectedDatabase(
            url: existing,
            needsAuthorization: !fileManager.isReadableFile(atPath: existing.path)
        )
    }

    /// Returns the legacy Realm file when Clipy 1.2.x data exists.
    static func detectLegacyRealm(in candidates: [URL]) -> URL? {
        detectDatabase(in: candidates)?.url
    }

    // MARK: - Preview

    static func summary(from sourceURL: URL) throws -> SourceSummary {
        try withSnapshot(of: sourceURL) { snapshotURL in
            let database = try openReadOnly(snapshotURL)
            defer { sqlite3_close(database) }

            let historyEntries = try countRows(
                in: "pasteboardHistories",
                sql: "SELECT COUNT(*) FROM \"pasteboardHistories\"",
                in: database
            )
            let snippetGroupCount = try countRows(
                in: "snippetFolders",
                sql: "SELECT COUNT(*) FROM \"snippetFolders\"",
                in: database
            )
            let snippetCount = try countRows(
                in: "snippets",
                sql: """
                    SELECT COUNT(*)
                    FROM "snippets" s
                    INNER JOIN "snippetFolders" f ON s."folderID" = f."id"
                    """,
                in: database
            )
            return SourceSummary(
                sourceURL: sourceURL,
                historyEntries: historyEntries,
                snippetGroupCount: snippetGroupCount,
                snippetCount: snippetCount
            )
        }
    }

    // MARK: - Streaming extraction

    static func stream(
        from sourceURL: URL,
        maxClipsPerChunk: Int = ExternalImportChunkBuffer.defaultMaxClipsPerChunk,
        maxChunkPayloadBytes: Int = ExternalImportChunkBuffer.defaultMaxChunkPayloadBytes,
        onProgress: (@Sendable (Int, Int) -> Void)? = nil,
        onClipChunk: ([ExternalImportClip]) throws -> Void,
        onSnippetGroupChunk: ([ExternalImportSnippetGroup]) throws -> Void
    ) async throws -> StreamSummary {
        try await withSnapshotAsync(of: sourceURL) { snapshotURL in
            let database = try openReadOnly(snapshotURL)
            defer { sqlite3_close(database) }

            let histories = try readHistories(from: database)
            var candidatesByHistory = try readContentMetadata(from: database)
            let blobStatement = try prepareContentBlobStatement(in: database)
            defer { sqlite3_finalize(blobStatement) }

            var chunkBuffer = ExternalImportChunkBuffer(
                maxClipsPerChunk: maxClipsPerChunk,
                maxChunkPayloadBytes: maxChunkPayloadBytes
            )
            var skippedUnsupported = 0
            let total = histories.count

            for (index, history) in histories.enumerated() {
                let candidates = candidatesByHistory.removeValue(forKey: history.id) ?? []
                let payload = try await payload(from: candidates) { assetID in
                    try readContentBlob(
                        assetID: assetID,
                        statement: blobStatement,
                        database: database
                    )
                }
                if let payload {
                    let clip = autoreleasepool {
                        let createdAtMs =
                            unixSecondsToUnixMillis(history.createdAt)
                            ?? unixSecondsToUnixMillis(history.updateAt)
                        return ExternalImportClip(
                            zone: .history,
                            payload: payload,
                            createdAtMs: createdAtMs,
                            sidecar: sidecarOption(deviceID: history.deviceID)
                        )
                    }
                    try chunkBuffer.append(clip) { chunk in
                        try autoreleasepool {
                            try onClipChunk(chunk)
                        }
                    }
                } else {
                    skippedUnsupported += 1
                }

                let processed = index + 1
                if processed == total || processed.isMultiple(of: 20) {
                    onProgress?(processed, total)
                }
            }

            try chunkBuffer.flushRemaining { chunk in
                try autoreleasepool {
                    try onClipChunk(chunk)
                }
            }

            let folders = try readSnippetFolders(from: database)
            let groups = snippetGroups(from: folders)
            var start = 0
            while start < groups.count {
                let end = min(start + maxSnippetGroupsPerChunk, groups.count)
                let slice = Array(groups[start..<end])
                try autoreleasepool {
                    try onSnippetGroupChunk(slice)
                }
                start = end
            }

            return StreamSummary(skippedUnsupported: skippedUnsupported)
        }
    }

    private static func snippetGroups(
        from folders: [SnippetFolderRecord]
    ) -> [ExternalImportSnippetGroup] {
        folders.enumerated().map { folderOrder, folder in
            ExternalImportSnippetGroup(
                name: folder.title,
                order: Int32(clamping: folderOrder + 1),
                enabled: folder.isEnabled,
                snippets: folder.snippets.enumerated().map { snippetOrder, snippet in
                    ExternalImportSnippet(
                        title: snippet.title,
                        body: snippet.content,
                        order: Int32(clamping: snippetOrder + 1),
                        enabled: snippet.isEnabled
                    )
                }
            )
        }
    }
}
