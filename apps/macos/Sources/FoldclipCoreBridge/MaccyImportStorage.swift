import Darwin
import Foundation
import SQLite3

extension MaccyImporter {
    // MARK: - Queries

    static func readItems(from database: OpaquePointer) throws -> [ItemRecord] {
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

    static func readContentMetadata(
        from database: OpaquePointer
    ) throws -> [Int64: [ExternalImportContentCandidate<Int64>]] {
        // INNER JOIN drops `ZITEM IS NULL` orphans and dangling foreign keys alike;
        // omit ZVALUE here so only the single winning format BLOB is read per item.
        let sql = """
        SELECT c.ZITEM, c.Z_PK, c.ZTYPE
        FROM ZHISTORYITEMCONTENT c
        INNER JOIN ZHISTORYITEM i ON c.ZITEM = i.Z_PK
        WHERE c.ZVALUE IS NOT NULL
        ORDER BY c.ZITEM, c.Z_PK
        """
        let statement = try prepare(sql, in: database)
        defer { sqlite3_finalize(statement) }

        var candidatesByItem: [Int64: [ExternalImportContentCandidate<Int64>]] = [:]
        while true {
            let rc = sqlite3_step(statement)
            if rc == SQLITE_DONE {
                break
            }
            guard rc == SQLITE_ROW else {
                throw MaccyImportError.queryFailed(errorMessage(database))
            }
            guard let type = stringColumn(statement, 2) else {
                continue
            }
            let itemKey = sqlite3_column_int64(statement, 0)
            let contentPK = sqlite3_column_int64(statement, 1)
            candidatesByItem[itemKey, default: []].append(
                ExternalImportContentCandidate(id: contentPK, type: type)
            )
        }
        return candidatesByItem
    }

    static func prepareContentBlobStatement(in database: OpaquePointer) throws -> OpaquePointer {
        try prepare("SELECT ZVALUE FROM ZHISTORYITEMCONTENT WHERE Z_PK = ?", in: database)
    }

    static func readContentBlob(
        primaryKey: Int64,
        statement: OpaquePointer,
        database: OpaquePointer
    ) throws -> Data? {
        try ExternalImportStorage.querySingleBlob(
            statement: statement,
            database: database,
            bind: { ExternalImportStorage.bindInt64(primaryKey, at: 1, statement: $0) },
            mapError: { MaccyImportError($0) }
        )
    }

    // MARK: - Snapshot + SQLite

    static func withSnapshot<T>(of sourceURL: URL, body: (URL) throws -> T) throws -> T {
        try ExternalImportStorage.withSnapshot(
            of: sourceURL,
            temporaryDirectoryPrefix: "foldclip-maccy",
            mapError: { MaccyImportError($0) },
            body: body
        )
    }

    static func withSnapshotAsync<T>(
        of sourceURL: URL,
        body: (URL) async throws -> T
    ) async throws -> T {
        try await ExternalImportStorage.withSnapshotAsync(
            of: sourceURL,
            temporaryDirectoryPrefix: "foldclip-maccy",
            mapError: { MaccyImportError($0) },
            body: body
        )
    }

    static func openReadOnly(_ snapshotURL: URL) throws -> OpaquePointer {
        try ExternalImportStorage.openReadOnly(snapshotURL, mapError: { MaccyImportError($0) })
    }

    static func prepare(_ sql: String, in database: OpaquePointer) throws -> OpaquePointer {
        try ExternalImportStorage.prepare(sql, in: database, mapError: { MaccyImportError($0) })
    }

    static func errorMessage(_ database: OpaquePointer) -> String {
        ExternalImportStorage.errorMessage(database)
    }

    private static func stringColumn(_ statement: OpaquePointer, _ index: Int32) -> String? {
        ExternalImportStorage.stringColumn(statement, index)
    }

    private static func doubleColumn(_ statement: OpaquePointer, _ index: Int32) -> Double? {
        ExternalImportStorage.doubleColumn(statement, index)
    }

    static func pinColumn(_ statement: OpaquePointer, _ index: Int32) -> String? {
        ExternalImportStorage.stringColumn(statement, index)
    }
}

extension MaccyImportError {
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
