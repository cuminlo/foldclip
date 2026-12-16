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

/// Read-only adapter that snapshots Maccy's SQLite store and converts supported entries into
/// `ExternalImportClip` values. All writing, dedupe, naming, Sidecar and GC happen in the core
/// via `FoldclipStore.importExternalBatch`.
@MainActor
enum MaccyImporter {
    struct DetectedDatabase: Equatable {
        let url: URL
        let needsAuthorization: Bool
    }

    struct SourceSummary: Equatable {
        let sourceURL: URL
        let totalEntries: Int
        let pinnedEntries: Int
        let historyEntries: Int
    }

    struct Extraction {
        let clips: [ExternalImportClip]
        let skippedUnsupported: Int
    }

    struct ItemRecord {
        let primaryKey: Int64
        let application: String?
        let firstCopiedAt: Double?
        let lastCopiedAt: Double?
        let pin: String?
    }

    struct ContentRecord {
        let type: String
        let value: Data
    }

    /// Standard Maccy database locations: sandboxed release first, non-sandboxed build fallback.
    nonisolated static var defaultDatabaseURLs: [URL] {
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
    nonisolated static func detectDatabase(in candidates: [URL]) -> DetectedDatabase? {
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

    // MARK: - Extraction

    static func extract(from sourceURL: URL) throws -> Extraction {
        try withSnapshot(of: sourceURL) { snapshotURL in
            let database = try openReadOnly(snapshotURL)
            defer { sqlite3_close(database) }

            let items = try readItems(from: database)
            let contentsByItem = try readContents(from: database)

            var clips: [ExternalImportClip] = []
            var skippedUnsupported = 0
            var applicationNameCache: [String: String] = [:]
            for item in items {
                let contents = contentsByItem[item.primaryKey] ?? []
                guard let payload = payload(from: contents) else {
                    skippedUnsupported += 1
                    continue
                }
                let zone: ClipZone = isNonEmptyPin(item.pin) ? .pinned : .history
                let createdAtMs = coreDataTimestampToUnixMillis(item.lastCopiedAt)
                    ?? coreDataTimestampToUnixMillis(item.firstCopiedAt)
                clips.append(
                    ExternalImportClip(
                        zone: zone,
                        payload: payload,
                        createdAtMs: createdAtMs,
                        sidecar: sidecarOption(
                            for: item.application,
                            applicationNameCache: &applicationNameCache
                        )
                    )
                )
            }
            return Extraction(clips: clips, skippedUnsupported: skippedUnsupported)
        }
    }

    private static func isNonEmptyPin(_ pin: String?) -> Bool {
        guard let pin else { return false }
        return !pin.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }
}
