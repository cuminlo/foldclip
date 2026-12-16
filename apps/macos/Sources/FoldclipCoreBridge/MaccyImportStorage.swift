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

    static func readContents(from database: OpaquePointer) throws -> [Int64: [ContentRecord]] {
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

    static func withSnapshot<T>(of sourceURL: URL, body: (URL) throws -> T) throws -> T {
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
            throw MaccyImportError.unreadableDatabase(message)
        }
        return database
    }

    static func prepare(_ sql: String, in database: OpaquePointer) throws -> OpaquePointer {
        var statement: OpaquePointer?
        let rc = sql.withCString { sqlPointer in
            sqlite3_prepare_v2(database, sqlPointer, -1, &statement, nil)
        }
        guard rc == SQLITE_OK, let statement else {
            throw MaccyImportError.queryFailed(errorMessage(database))
        }
        return statement
    }

    static func errorMessage(_ database: OpaquePointer) -> String {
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

    static func pinColumn(_ statement: OpaquePointer, _ index: Int32) -> String? {
        guard sqlite3_column_type(statement, index) != SQLITE_NULL else {
            return nil
        }
        let text = stringColumn(statement, index) ?? ""
        return text
    }
}
