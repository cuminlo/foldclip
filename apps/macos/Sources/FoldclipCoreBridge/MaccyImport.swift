import AppKit
import CoreGraphics
import Darwin
import Foundation
import ImageIO
import SQLite3
import UniformTypeIdentifiers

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

    private struct ItemRecord {
        let primaryKey: Int64
        let application: String?
        let firstCopiedAt: Double?
        let lastCopiedAt: Double?
        let pin: String?
    }

    private struct ContentRecord {
        let type: String
        let value: Data
    }

    private static let plainTextTypes = ["public.utf8-plain-text", "NSStringPboardType"]
    private static let rtfTypes = ["public.rtf", "NSRTFPboardType"]
    private static let htmlTypes = ["public.html", "NSHTMLPboardType"]
    private static let imageTypePriority = [
        "public.png",
        "public.jpeg",
        "public.tiff",
        "public.heic",
        "public.image",
    ]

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
                if isNonEmptyPin(pinFromRow(statement)) {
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

    private static func readItems(from database: OpaquePointer) throws -> [ItemRecord] {
        let sql = """
        SELECT Z_PK, ZAPPLICATION, ZFIRSTCOPIEDAT, ZLASTCOPIEDAT, ZPIN
        FROM ZHISTORYITEM
        ORDER BY Z_PK
        """
        let statement = try prepare(sql, in: database)
        defer { sqlite3_finalize(statement) }

        var items: [ItemRecord] = []
        while true {
            let rc = sqlite3_step(statement)
            if rc == SQLITE_DONE {
                break
            }
            guard rc == SQLITE_ROW else {
                throw MaccyImportError.queryFailed(errorMessage(database))
            }
            items.append(
                ItemRecord(
                    primaryKey: sqlite3_column_int64(statement, 0),
                    application: stringColumn(statement, 1),
                    firstCopiedAt: doubleColumn(statement, 2),
                    lastCopiedAt: doubleColumn(statement, 3),
                    pin: pinColumn(statement, 4)
                )
            )
        }
        return items
    }

    private static func readContents(from database: OpaquePointer) throws -> [Int64: [ContentRecord]] {
        // INNER JOIN drops `ZITEM IS NULL` orphans and dangling foreign keys alike.
        let sql = """
        SELECT c.ZITEM, c.ZTYPE, c.ZVALUE
        FROM ZHISTORYITEMCONTENT c
        INNER JOIN ZHISTORYITEM i ON c.ZITEM = i.Z_PK
        ORDER BY c.ZITEM, c.Z_PK
        """
        let statement = try prepare(sql, in: database)
        defer { sqlite3_finalize(statement) }

        var contentsByItem: [Int64: [ContentRecord]] = [:]
        while true {
            let rc = sqlite3_step(statement)
            if rc == SQLITE_DONE {
                break
            }
            guard rc == SQLITE_ROW else {
                throw MaccyImportError.queryFailed(errorMessage(database))
            }
            guard let type = stringColumn(statement, 1),
                  let value = blobColumn(statement, 2) else {
                continue
            }
            let itemKey = sqlite3_column_int64(statement, 0)
            contentsByItem[itemKey, default: []].append(ContentRecord(type: type, value: value))
        }
        return contentsByItem
    }

    // MARK: - Snapshot + SQLite

    private static func withSnapshot<T>(of sourceURL: URL, body: (URL) throws -> T) throws -> T {
        let fileManager = FileManager.default
        var isDirectory: ObjCBool = false
        guard fileManager.fileExists(atPath: sourceURL.path, isDirectory: &isDirectory),
              !isDirectory.boolValue else {
            throw MaccyImportError.databaseNotFound
        }
        guard fileManager.isReadableFile(atPath: sourceURL.path) else {
            throw MaccyImportError.authorizationRequired
        }

        let snapshotDirectory = fileManager.temporaryDirectory
            .appendingPathComponent("foldclip-maccy-\(UUID().uuidString)", isDirectory: true)
        do {
            try fileManager.createDirectory(at: snapshotDirectory, withIntermediateDirectories: true)
        } catch {
            throw mapSnapshotError(error)
        }
        defer { try? fileManager.removeItem(at: snapshotDirectory) }

        let snapshotURL = snapshotDirectory.appendingPathComponent(
            sourceURL.lastPathComponent,
            isDirectory: false
        )
        do {
            try fileManager.copyItem(at: sourceURL, to: snapshotURL)
            for suffix in ["-wal", "-shm"] {
                let companion = URL(fileURLWithPath: sourceURL.path + suffix, isDirectory: false)
                if fileManager.fileExists(atPath: companion.path) {
                    let destination = URL(fileURLWithPath: snapshotURL.path + suffix, isDirectory: false)
                    try fileManager.copyItem(at: companion, to: destination)
                }
            }
        } catch {
            throw mapSnapshotError(error)
        }
        return try body(snapshotURL)
    }

    private static func mapSnapshotError(_ error: Error) -> MaccyImportError {
        let nsError = error as NSError
        if nsError.domain == NSCocoaErrorDomain,
           nsError.code == CocoaError.Code.fileReadNoSuchFile.rawValue {
            return .databaseNotFound
        }
        if isAuthorizationError(nsError) {
            return .authorizationRequired
        }
        return .snapshotFailed(error.localizedDescription)
    }

    private static func isAuthorizationError(_ error: NSError) -> Bool {
        if error.domain == NSCocoaErrorDomain,
           error.code == CocoaError.Code.fileReadNoPermission.rawValue
            || error.code == CocoaError.Code.fileWriteNoPermission.rawValue {
            return true
        }
        if error.domain == NSPOSIXErrorDomain,
           error.code == Int(EACCES) || error.code == Int(EPERM) {
            return true
        }
        if let underlying = error.userInfo[NSUnderlyingErrorKey] as? NSError {
            return isAuthorizationError(underlying)
        }
        return false
    }

    private static func openReadOnly(_ snapshotURL: URL) throws -> OpaquePointer {
        var database: OpaquePointer?
        let rc = snapshotURL.path.withCString { path in
            sqlite3_open_v2(path, &database, SQLITE_OPEN_READONLY, nil)
        }
        guard rc == SQLITE_OK, let database else {
            let message = database.map { String(cString: sqlite3_errmsg($0)) } ?? "SQLite 错误 \(rc)"
            if let database {
                sqlite3_close(database)
            }
            throw MaccyImportError.unreadableDatabase(message)
        }
        return database
    }

    private static func prepare(_ sql: String, in database: OpaquePointer) throws -> OpaquePointer {
        var statement: OpaquePointer?
        let rc = sql.withCString { sqlPointer in
            sqlite3_prepare_v2(database, sqlPointer, -1, &statement, nil)
        }
        guard rc == SQLITE_OK, let statement else {
            throw MaccyImportError.queryFailed(errorMessage(database))
        }
        return statement
    }

    private static func errorMessage(_ database: OpaquePointer) -> String {
        String(cString: sqlite3_errmsg(database))
    }

    private static func stringColumn(_ statement: OpaquePointer, _ index: Int32) -> String? {
        guard sqlite3_column_type(statement, index) != SQLITE_NULL,
              let pointer = sqlite3_column_text(statement, index) else {
            return nil
        }
        let byteCount = Int(sqlite3_column_bytes(statement, index))
        guard byteCount > 0 else {
            return ""
        }
        return String(
            decoding: Data(bytes: pointer, count: byteCount),
            as: UTF8.self
        )
    }

    private static func blobColumn(_ statement: OpaquePointer, _ index: Int32) -> Data? {
        guard sqlite3_column_type(statement, index) != SQLITE_NULL else {
            return nil
        }
        let byteCount = Int(sqlite3_column_bytes(statement, index))
        guard byteCount > 0 else {
            return Data()
        }
        guard let pointer = sqlite3_column_blob(statement, index) else {
            return nil
        }
        return Data(bytes: pointer, count: byteCount)
    }

    private static func doubleColumn(_ statement: OpaquePointer, _ index: Int32) -> Double? {
        guard sqlite3_column_type(statement, index) != SQLITE_NULL else {
            return nil
        }
        return sqlite3_column_double(statement, index)
    }

    private static func pinColumn(_ statement: OpaquePointer, _ index: Int32) -> String? {
        guard sqlite3_column_type(statement, index) != SQLITE_NULL else {
            return nil
        }
        let text = stringColumn(statement, index) ?? ""
        return text
    }

    private static func pinFromRow(_ statement: OpaquePointer) -> String? {
        pinColumn(statement, 0)
    }

    private static func isNonEmptyPin(_ pin: String?) -> Bool {
        guard let pin else { return false }
        return !pin.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    // MARK: - Field conversion

    private static func coreDataTimestampToUnixMillis(_ value: Double?) -> Int64? {
        guard let value, value.isFinite else { return nil }
        let millis = ((value + 978_307_200.0) * 1_000.0).rounded()
        guard millis.isFinite, millis >= 0, millis <= Double(Int64.max) else { return nil }
        return Int64(millis)
    }

    private static func sidecarOption(
        for application: String?,
        applicationNameCache: inout [String: String]
    ) -> SidecarOption {
        guard let sourceApp = application?.trimmingCharacters(in: .whitespacesAndNewlines),
              !sourceApp.isEmpty else {
            return .disabled
        }
        let sourceAppName: String?
        if let cached = applicationNameCache[sourceApp] {
            sourceAppName = cached.isEmpty ? nil : cached
        } else {
            let resolved = resolvedApplicationName(for: sourceApp)
            applicationNameCache[sourceApp] = resolved ?? ""
            sourceAppName = resolved
        }
        return .enabled(
            ClipOrigin(
                sourceApp: sourceApp,
                sourceAppName: sourceAppName,
                device: nil
            )
        )
    }

    private static func resolvedApplicationName(for bundleIdentifier: String) -> String? {
        guard let appURL = NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundleIdentifier) else {
            return nil
        }
        let localizedName = (try? appURL.resourceValues(forKeys: [.localizedNameKey]))?.localizedName?
            .trimmingCharacters(in: .whitespacesAndNewlines)
        if let localizedName, !localizedName.isEmpty {
            let stripped = localizedName.hasSuffix(".app")
                ? String(localizedName.dropLast(4))
                : localizedName
            if !stripped.isEmpty {
                return stripped
            }
        }
        let bundle = Bundle(url: appURL)
        let bundleName = (bundle?.localizedInfoDictionary?["CFBundleDisplayName"] as? String)
            ?? (bundle?.localizedInfoDictionary?["CFBundleName"] as? String)
            ?? (bundle?.object(forInfoDictionaryKey: "CFBundleDisplayName") as? String)
            ?? (bundle?.object(forInfoDictionaryKey: "CFBundleName") as? String)
        if let bundleName {
            let trimmed = bundleName.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty {
                return trimmed
            }
        }
        let fallback = appURL.deletingPathExtension().lastPathComponent
        return fallback.isEmpty ? nil : fallback
    }

    // MARK: - Payload conversion

    private static func payload(from contents: [ContentRecord]) -> ExternalImportClipPayload? {
        for preferredType in imageTypePriority {
            for content in contents where matches(type: content.type, expected: preferredType) {
                if let png = imagePayload(forType: preferredType, data: content.value) {
                    return .image(png)
                }
            }
        }
        if let text = textPayload(from: contents) {
            return .text(text)
        }
        return nil
    }

    private static func matches(type: String, expected: String) -> Bool {
        type.caseInsensitiveCompare(expected) == .orderedSame
    }

    private static func imagePayload(forType type: String, data: Data) -> Data? {
        guard !data.isEmpty else { return nil }
        if type == "public.png", isPNG(data) {
            return data
        }
        if type == "public.jpeg", isJPEG(data) {
            return data
        }
        return transcodeToPNG(data)
    }

    private static func isPNG(_ data: Data) -> Bool {
        data.starts(with: [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A])
    }

    private static func isJPEG(_ data: Data) -> Bool {
        data.starts(with: [0xFF, 0xD8, 0xFF])
    }

    private static func transcodeToPNG(_ data: Data) -> Data? {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil),
              let image = CGImageSourceCreateImageAtIndex(source, 0, nil) else {
            return nil
        }
        let output = NSMutableData()
        guard let destination = CGImageDestinationCreateWithData(
            output as CFMutableData,
            UTType.png.identifier as CFString,
            1,
            nil
        ) else {
            return nil
        }
        CGImageDestinationAddImage(destination, image, nil)
        guard CGImageDestinationFinalize(destination) else {
            return nil
        }
        let png = output as Data
        return isPNG(png) ? png : nil
    }

    private static func textPayload(from contents: [ContentRecord]) -> String? {
        for preferredType in plainTextTypes {
            for content in contents where matches(type: content.type, expected: preferredType) {
                if let text = String(data: content.value, encoding: .utf8), !isBlank(text) {
                    return text
                }
            }
        }
        for preferredType in rtfTypes {
            for content in contents where matches(type: content.type, expected: preferredType) {
                if let text = attributedText(from: content.value, documentType: .rtf), !isBlank(text) {
                    return text
                }
            }
        }
        for preferredType in htmlTypes {
            for content in contents where matches(type: content.type, expected: preferredType) {
                if let text = attributedText(from: content.value, documentType: .html), !isBlank(text) {
                    return text
                }
            }
        }
        return nil
    }

    private static func attributedText(
        from data: Data,
        documentType: NSAttributedString.DocumentType
    ) -> String? {
        var options: [NSAttributedString.DocumentReadingOptionKey: Any] = [
            .documentType: documentType,
        ]
        if documentType == .html {
            options[.characterEncoding] = String.Encoding.utf8.rawValue
        }
        guard let attributed = try? NSAttributedString(
            data: data,
            options: options,
            documentAttributes: nil
        ) else {
            return nil
        }
        return attributed.string
    }

    private static func isBlank(_ text: String) -> Bool {
        text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }
}
