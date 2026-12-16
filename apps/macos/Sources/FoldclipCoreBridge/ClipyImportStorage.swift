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

    static func readContentMetadata(
        from database: OpaquePointer
    ) throws -> [String: [ExternalImportContentCandidate<String>]] {
        // INNER JOIN drops dangling assets whose history row no longer exists;
        // omit `data` BLOBs here so only the winning format BLOB is read per item.
        let sql = """
            SELECT a."pasteboardHistoryID", a."id", a."pasteboardType"
            FROM "pasteboardHistoryAssets" a
            INNER JOIN "pasteboardHistories" h ON a."pasteboardHistoryID" = h."id"
            WHERE a."data" IS NOT NULL
            ORDER BY a."pasteboardHistoryID", a."index", a."id"
            """
        let statement = try prepare(sql, in: database)
        defer { sqlite3_finalize(statement) }

        var candidatesByHistory: [String: [ExternalImportContentCandidate<String>]] = [:]
        while true {
            let rc = sqlite3_step(statement)
            if rc == SQLITE_DONE {
                break
            }
            guard rc == SQLITE_ROW else {
                throw ClipyImportError.queryFailed(errorMessage(database))
            }
            guard let historyID = stringColumn(statement, 0),
                let assetID = stringColumn(statement, 1),
                let type = stringColumn(statement, 2)
            else {
                continue
            }
            candidatesByHistory[historyID, default: []].append(
                ExternalImportContentCandidate(id: assetID, type: type)
            )
        }
        return candidatesByHistory
    }

    static func prepareContentBlobStatement(in database: OpaquePointer) throws -> OpaquePointer {
        try prepare("SELECT \"data\" FROM \"pasteboardHistoryAssets\" WHERE \"id\" = ?", in: database)
    }

    static func readContentBlob(
        assetID: String,
        statement: OpaquePointer,
        database: OpaquePointer
    ) throws -> Data? {
        try ExternalImportStorage.querySingleBlob(
            statement: statement,
            database: database,
            bind: { ExternalImportStorage.bindText(assetID, at: 1, statement: $0) },
            mapError: { ClipyImportError($0) }
        )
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
        try ExternalImportStorage.withSnapshot(
            of: sourceURL,
            temporaryDirectoryPrefix: "foldclip-clipy",
            mapError: { ClipyImportError($0) },
            body: body
        )
    }

    static func withSnapshotAsync<T>(
        of sourceURL: URL,
        body: (URL) async throws -> T
    ) async throws -> T {
        try await ExternalImportStorage.withSnapshotAsync(
            of: sourceURL,
            temporaryDirectoryPrefix: "foldclip-clipy",
            mapError: { ClipyImportError($0) },
            body: body
        )
    }

    static func openReadOnly(_ snapshotURL: URL) throws -> OpaquePointer {
        try ExternalImportStorage.openReadOnly(snapshotURL, mapError: { ClipyImportError($0) })
    }

    static func prepare(_ sql: String, in database: OpaquePointer) throws -> OpaquePointer {
        try ExternalImportStorage.prepare(sql, in: database, mapError: { ClipyImportError($0) })
    }

    static func errorMessage(_ database: OpaquePointer) -> String {
        ExternalImportStorage.errorMessage(database)
    }

    private static func stringColumn(_ statement: OpaquePointer, _ index: Int32) -> String? {
        ExternalImportStorage.stringColumn(statement, index)
    }

    private static func integerColumn(_ statement: OpaquePointer, _ index: Int32) -> Int64? {
        ExternalImportStorage.integerColumn(statement, index)
    }
}

extension ClipyImportError {
    init(_ error: ExternalImportStorageError) {
        switch error {
        case .databaseNotFound:
            self = .databaseNotFound
        case .authorizationRequired:
            self = .authorizationRequired
        case .snapshotFailed(let message):
            self = .snapshotFailed(message)
        case .unreadableDatabase(let message):
            self = .unreadableDatabase(message)
        case .queryFailed(let message):
            self = .queryFailed(message)
        }
    }
}
