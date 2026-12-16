import Darwin
import Foundation
import SQLite3

extension ClipyImporter {
    // MARK: - Queries

    static func countRows(in table: String, sql: String, in database: OpaquePointer) throws -> Int {
        let statement = try prepare(sql, in: database)
        defer { sqlite3_finalize(statement) }

        let rc = sqlite3_step(statement)
        guard rc == SQLITE_ROW else {
            throw ClipyImportError.queryFailed(
                "无法读取 \(table)：\(errorMessage(database))"
            )
        }
        return Int(sqlite3_column_int64(statement, 0))
    }

    static func readHistories(from database: OpaquePointer) throws -> [HistoryRecord] {
        let createdAtExpression =
            try hasColumn(
                "createdAt",
                inTable: "pasteboardHistories",
                database: database
            ) ? "\"createdAt\"" : "NULL"
        let sql = """
            SELECT "id", \(createdAtExpression), "updateAt", "deviceID"
            FROM "pasteboardHistories"
            ORDER BY "updateAt", "id"
            """
        let statement = try prepare(sql, in: database)
        defer { sqlite3_finalize(statement) }

        var histories: [HistoryRecord] = []
        while true {
            let rc = sqlite3_step(statement)
            if rc == SQLITE_DONE {
                break
            }
            guard rc == SQLITE_ROW else {
                throw ClipyImportError.queryFailed(errorMessage(database))
            }
            guard let id = stringColumn(statement, 0) else {
                continue
            }
            histories.append(
                HistoryRecord(
                    id: id,
                    createdAt: integerColumn(statement, 1),
                    updateAt: integerColumn(statement, 2),
                    deviceID: stringColumn(statement, 3)
                )
            )
        }
        return histories
    }

    static func readContents(from database: OpaquePointer) throws -> [String: [ContentRecord]] {
        // INNER JOIN drops dangling assets whose history row no longer exists.
        let sql = """
            SELECT a."pasteboardHistoryID", a."pasteboardType", a."data"
            FROM "pasteboardHistoryAssets" a
            INNER JOIN "pasteboardHistories" h ON a."pasteboardHistoryID" = h."id"
            ORDER BY a."pasteboardHistoryID", a."index", a."id"
            """
        let statement = try prepare(sql, in: database)
        defer { sqlite3_finalize(statement) }

        var contentsByHistory: [String: [ContentRecord]] = [:]
        while true {
            let rc = sqlite3_step(statement)
            if rc == SQLITE_DONE {
                break
            }
            guard rc == SQLITE_ROW else {
                throw ClipyImportError.queryFailed(errorMessage(database))
            }
            guard let historyID = stringColumn(statement, 0),
                let type = stringColumn(statement, 1),
                let value = blobColumn(statement, 2)
            else {
                continue
            }
            contentsByHistory[historyID, default: []].append(
                ContentRecord(type: type, value: value)
            )
        }
        return contentsByHistory
    }

    static func readSnippetFolders(from database: OpaquePointer) throws -> [SnippetFolderRecord] {
        let foldersStatement = try prepare(
            """
            SELECT "id", "title", "isEnabled"
            FROM "snippetFolders"
            ORDER BY "index", "id"
            """,
            in: database
        )
        defer { sqlite3_finalize(foldersStatement) }

        var folderOrder: [String] = []
        var folderTitles: [String: String] = [:]
        var folderEnabled: [String: Bool] = [:]
        while true {
            let rc = sqlite3_step(foldersStatement)
            if rc == SQLITE_DONE {
                break
            }
            guard rc == SQLITE_ROW else {
                throw ClipyImportError.queryFailed(errorMessage(database))
            }
            guard let id = stringColumn(foldersStatement, 0) else {
                continue
            }
            folderOrder.append(id)
            folderTitles[id] = stringColumn(foldersStatement, 1) ?? ""
            folderEnabled[id] = integerColumn(foldersStatement, 2).map { $0 != 0 } ?? true
        }

        let snippetsStatement = try prepare(
            """
            SELECT s."folderID", s."title", s."content", s."isEnabled"
            FROM "snippets" s
            INNER JOIN "snippetFolders" f ON s."folderID" = f."id"
            ORDER BY f."index", f."id", s."index", s."id"
            """,
            in: database
        )
        defer { sqlite3_finalize(snippetsStatement) }

        var snippetsByFolder: [String: [SnippetRecord]] = [:]
        while true {
            let rc = sqlite3_step(snippetsStatement)
            if rc == SQLITE_DONE {
                break
            }
            guard rc == SQLITE_ROW else {
                throw ClipyImportError.queryFailed(errorMessage(database))
            }
            guard let folderID = stringColumn(snippetsStatement, 0) else {
                continue
            }
            snippetsByFolder[folderID, default: []].append(
                SnippetRecord(
                    folderID: folderID,
                    title: stringColumn(snippetsStatement, 1) ?? "",
                    content: stringColumn(snippetsStatement, 2) ?? "",
                    isEnabled: integerColumn(snippetsStatement, 3).map { $0 != 0 } ?? true
                )
            )
        }

        return folderOrder.map { id in
            SnippetFolderRecord(
                id: id,
                title: folderTitles[id] ?? "",
                isEnabled: folderEnabled[id] ?? true,
                snippets: snippetsByFolder[id] ?? []
            )
        }
    }

    private static func hasColumn(
        _ column: String,
        inTable table: String,
        database: OpaquePointer
    ) throws -> Bool {
        let escapedTable = table.replacingOccurrences(of: "\"", with: "\"\"")
        let statement = try prepare("PRAGMA table_info(\"\(escapedTable)\")", in: database)
        defer { sqlite3_finalize(statement) }

        while true {
            let rc = sqlite3_step(statement)
            if rc == SQLITE_DONE {
                return false
            }
            guard rc == SQLITE_ROW else {
                throw ClipyImportError.queryFailed(errorMessage(database))
            }
            if let name = stringColumn(statement, 1),
                name.caseInsensitiveCompare(column) == .orderedSame
            {
                return true
            }
        }
    }

    // MARK: - Snapshot + SQLite

    static func withSnapshot<T>(of sourceURL: URL, body: (URL) throws -> T) throws -> T {
        let fileManager = FileManager.default
        var isDirectory: ObjCBool = false
        guard fileManager.fileExists(atPath: sourceURL.path, isDirectory: &isDirectory),
            !isDirectory.boolValue
        else {
            throw ClipyImportError.databaseNotFound
        }
        guard fileManager.isReadableFile(atPath: sourceURL.path) else {
            throw ClipyImportError.authorizationRequired
        }

        let snapshotDirectory = fileManager.temporaryDirectory
            .appendingPathComponent("foldclip-clipy-\(UUID().uuidString)", isDirectory: true)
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

    private static func mapSnapshotError(_ error: Error) -> ClipyImportError {
        let nsError = error as NSError
        if nsError.domain == NSCocoaErrorDomain,
            nsError.code == CocoaError.Code.fileReadNoSuchFile.rawValue
        {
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
                || error.code == CocoaError.Code.fileWriteNoPermission.rawValue
        {
            return true
        }
        if error.domain == NSPOSIXErrorDomain,
            error.code == Int(EACCES) || error.code == Int(EPERM)
        {
            return true
        }
        if let underlying = error.userInfo[NSUnderlyingErrorKey] as? NSError {
            return isAuthorizationError(underlying)
        }
        return false
    }

    static func openReadOnly(_ snapshotURL: URL) throws -> OpaquePointer {
        var database: OpaquePointer?
        let rc = snapshotURL.path.withCString { path in
            sqlite3_open_v2(path, &database, SQLITE_OPEN_READONLY, nil)
        }
        guard rc == SQLITE_OK, let database else {
            let message = database.map { String(cString: sqlite3_errmsg($0)) } ?? "SQLite 错误 \(rc)"
            if let database {
                sqlite3_close(database)
            }
            throw ClipyImportError.unreadableDatabase(message)
        }
        return database
    }

    static func prepare(_ sql: String, in database: OpaquePointer) throws -> OpaquePointer {
        var statement: OpaquePointer?
        let rc = sql.withCString { sqlPointer in
            sqlite3_prepare_v2(database, sqlPointer, -1, &statement, nil)
        }
        guard rc == SQLITE_OK, let statement else {
            throw ClipyImportError.queryFailed(errorMessage(database))
        }
        return statement
    }

    static func errorMessage(_ database: OpaquePointer) -> String {
        String(cString: sqlite3_errmsg(database))
    }

    private static func stringColumn(_ statement: OpaquePointer, _ index: Int32) -> String? {
        guard sqlite3_column_type(statement, index) != SQLITE_NULL,
            let pointer = sqlite3_column_text(statement, index)
        else {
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

    private static func integerColumn(_ statement: OpaquePointer, _ index: Int32) -> Int64? {
        guard sqlite3_column_type(statement, index) != SQLITE_NULL else {
            return nil
        }
        return sqlite3_column_int64(statement, index)
    }
}
