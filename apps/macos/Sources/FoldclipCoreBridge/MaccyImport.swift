import Foundation
import SQLite3

/// Errors surfaced while probing or importing a local Maccy database.
public enum MaccyImportError: LocalizedError, Equatable, Sendable {
    case databaseNotFound
    case authorizationRequired
    case snapshotFailed(String)
    case unreadableDatabase(String)
    case queryFailed(String)
    case noPendingImport

    public var errorDescription: String? {
        switch self {
        case .databaseNotFound:
            return "未找到 Maccy 数据文件 Storage.sqlite，请确认 Maccy 已在本机使用过或手动选择数据库文件。"
        case .authorizationRequired:
            return "无法直接读取 Maccy 数据文件，请点击「从 Maccy 导入」并选择 Storage.sqlite 以授权访问。"
        case .snapshotFailed(let message):
            return "无法创建 Maccy 数据快照：\(message)"
        case .unreadableDatabase(let message):
            return "无法以只读方式打开 Maccy 数据库：\(message)"
        case .queryFailed(let message):
            return "读取 Maccy 数据库失败：\(message)"
        case .noPendingImport:
            return "没有待确认的 Maccy 导入。"
        }
    }
}

/// Preview shown before committing a Maccy import, including the retention limits that apply.
public struct MaccyImportPreview: Equatable, Sendable {
    public let sourceURL: URL
    public let totalEntries: Int
    public let pinnedEntries: Int
    public let historyEntries: Int
    public let maxHistoryItems: UInt32
    public let maxHistoryAgeDays: UInt32

    public init(
        sourceURL: URL,
        totalEntries: Int,
        pinnedEntries: Int,
        historyEntries: Int,
        maxHistoryItems: UInt32,
        maxHistoryAgeDays: UInt32
    ) {
        self.sourceURL = sourceURL
        self.totalEntries = totalEntries
        self.pinnedEntries = pinnedEntries
        self.historyEntries = historyEntries
        self.maxHistoryItems = maxHistoryItems
        self.maxHistoryAgeDays = maxHistoryAgeDays
    }
}

/// Outcome of a completed Maccy import.
public struct MaccyImportResult: Equatable, Sendable {
    public let report: ExternalImportReport
    /// Source items skipped before reaching the core because they had no supported text or image payload.
    public let skippedUnsupported: Int

    public init(report: ExternalImportReport, skippedUnsupported: Int) {
        self.report = report
        self.skippedUnsupported = skippedUnsupported
    }

    /// Unsupported source items plus payloads the core rejected as invalid.
    public var totalSkipped: Int {
        skippedUnsupported + Int(report.clipsSkipped) + Int(report.snippetsSkipped)
    }
}

/// Read-only adapter that snapshots Maccy's SQLite store, loads only the highest-priority BLOB
/// per entry on demand, and streams converted `ExternalImportClip` chunks into a core
/// `ExternalImportSession`. All writing, dedupe, naming, Sidecar and GC happen in `foldclip-core`.
enum MaccyImporter {
    struct DetectedDatabase: Equatable, Sendable {
        let url: URL
        let needsAuthorization: Bool
    }

    struct SourceSummary: Equatable, Sendable {
        let sourceURL: URL
        let totalEntries: Int
        let pinnedEntries: Int
        let historyEntries: Int
    }

    struct StreamSummary: Equatable, Sendable {
        let skippedUnsupported: Int
    }

    struct ItemRecord: Sendable {
        let primaryKey: Int64
        let application: String?
        let firstCopiedAt: Double?
        let lastCopiedAt: Double?
        let pin: String?
    }

    /// Standard Maccy database locations: sandboxed release first, non-sandboxed build fallback.
    static var defaultDatabaseURLs: [URL] {
        let home = FileManager.default.homeDirectoryForCurrentUser
        return [
            home.appendingPathComponent(
                "Library/Containers/org.p0deje.Maccy/Data/Library/Application Support/Maccy/Storage.sqlite",
                isDirectory: false
            ),
            home.appendingPathComponent(
                "Library/Application Support/Maccy/Storage.sqlite",
                isDirectory: false
            ),
        ]
    }

    /// Returns the first existing regular database file, noting when it cannot be read directly.
    static func detectDatabase(in candidates: [URL]) -> DetectedDatabase? {
        let fileManager = FileManager.default
        guard let existing = candidates.first(where: { candidate in
            var isDirectory: ObjCBool = false
            return fileManager.fileExists(atPath: candidate.path, isDirectory: &isDirectory)
                && !isDirectory.boolValue
        }) else {
            return nil
        }
        return DetectedDatabase(
            url: existing,
            needsAuthorization: !fileManager.isReadableFile(atPath: existing.path)
        )
    }

    // MARK: - Preview

    static func summary(from sourceURL: URL) throws -> SourceSummary {
        try withSnapshot(of: sourceURL) { snapshotURL in
            let database = try openReadOnly(snapshotURL)
            defer { sqlite3_close(database) }

            let statement = try prepare("SELECT ZPIN FROM ZHISTORYITEM", in: database)
            defer { sqlite3_finalize(statement) }

            var total = 0
            var pinned = 0
            while true {
                let rc = sqlite3_step(statement)
                if rc == SQLITE_DONE {
                    break
                }
                guard rc == SQLITE_ROW else {
                    throw MaccyImportError.queryFailed(errorMessage(database))
                }
                total += 1
                if isNonEmptyPin(pinColumn(statement, 0)) {
                    pinned += 1
                }
            }
            return SourceSummary(
                sourceURL: sourceURL,
                totalEntries: total,
                pinnedEntries: pinned,
                historyEntries: total - pinned
            )
        }
    }

    // MARK: - Streaming extraction

    static func stream(
        from sourceURL: URL,
        maxClipsPerChunk: Int = ExternalImportChunkBuffer.defaultMaxClipsPerChunk,
        maxChunkPayloadBytes: Int = ExternalImportChunkBuffer.defaultMaxChunkPayloadBytes,
        onProgress: (@Sendable (Int, Int) -> Void)? = nil,
        onClipChunk: ([ExternalImportClip]) throws -> Void
    ) async throws -> StreamSummary {
        try await withSnapshotAsync(of: sourceURL) { snapshotURL in
            let database = try openReadOnly(snapshotURL)
            defer { sqlite3_close(database) }

            let items = try readItems(from: database)
            var candidatesByItem = try readContentMetadata(from: database)
            let blobStatement = try prepareContentBlobStatement(in: database)
            defer { sqlite3_finalize(blobStatement) }

            var chunkBuffer = ExternalImportChunkBuffer(
                maxClipsPerChunk: maxClipsPerChunk,
                maxChunkPayloadBytes: maxChunkPayloadBytes
            )
            var skippedUnsupported = 0
            var applicationNameCache: [String: String] = [:]
            let total = items.count

            for (index, item) in items.enumerated() {
                let candidates = candidatesByItem.removeValue(forKey: item.primaryKey) ?? []
                let payload = try await payload(from: candidates) { contentPK in
                    try readContentBlob(
                        primaryKey: contentPK,
                        statement: blobStatement,
                        database: database
                    )
                }
                if let payload {
                    let clip = autoreleasepool {
                        let zone: ClipZone = isNonEmptyPin(item.pin) ? .pinned : .history
                        let createdAtMs = coreDataTimestampToUnixMillis(item.lastCopiedAt)
                            ?? coreDataTimestampToUnixMillis(item.firstCopiedAt)
                        let sidecar = sidecarOption(
                            for: item.application,
                            applicationNameCache: &applicationNameCache
                        )
                        return ExternalImportClip(
                            zone: zone,
                            payload: payload,
                            createdAtMs: createdAtMs,
                            sidecar: sidecar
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
            return StreamSummary(skippedUnsupported: skippedUnsupported)
        }
    }

    private static func isNonEmptyPin(_ pin: String?) -> Bool {
        guard let pin else { return false }
        return !pin.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }
}
