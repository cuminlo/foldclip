import Darwin
import Foundation
import SQLite3

/// Shared read-only SQLite snapshot and column helpers for external clipboard importers.
///
/// Importers keep their own error enums; callers map `ExternalImportStorageError` into the
/// domain error they expose to the rest of the app.
enum ExternalImportStorageError: Error {
    case databaseNotFound
    case authorizationRequired
    case snapshotFailed(String)
    case unreadableDatabase(String)
    case queryFailed(String)
}

enum ExternalImportStorage {
    private static let transientDestructor = unsafeBitCast(
        -1, to: sqlite3_destructor_type.self)

    static func withSnapshot<T>(
        of sourceURL: URL,
        temporaryDirectoryPrefix: String,
        mapError: (ExternalImportStorageError) -> any Error,
        body: (URL) throws -> T
    ) throws -> T {
        let prepared = try prepareSnapshot(
            of: sourceURL,
            temporaryDirectoryPrefix: temporaryDirectoryPrefix,
            mapError: mapError
        )
        defer { try? FileManager.default.removeItem(at: prepared.directory) }
        return try body(prepared.snapshot)
    }

    static func withSnapshotAsync<T>(
        of sourceURL: URL,
        temporaryDirectoryPrefix: String,
        mapError: (ExternalImportStorageError) -> any Error,
        body: (URL) async throws -> T
    ) async throws -> T {
        let prepared = try prepareSnapshot(
            of: sourceURL,
            temporaryDirectoryPrefix: temporaryDirectoryPrefix,
            mapError: mapError
        )
        defer { try? FileManager.default.removeItem(at: prepared.directory) }
        return try await body(prepared.snapshot)
    }

    private static func prepareSnapshot(
        of sourceURL: URL,
        temporaryDirectoryPrefix: String,
        mapError: (ExternalImportStorageError) -> any Error
    ) throws -> (directory: URL, snapshot: URL) {
        var isDirectory: ObjCBool = false
        guard FileManager.default.fileExists(atPath: sourceURL.path, isDirectory: &isDirectory),
            !isDirectory.boolValue
        else {
            throw mapError(.databaseNotFound)
        }
        guard FileManager.default.isReadableFile(atPath: sourceURL.path) else {
            throw mapError(.authorizationRequired)
        }

        let snapshotDirectory = FileManager.default.temporaryDirectory
            .appendingPathComponent(
                "\(temporaryDirectoryPrefix)-\(UUID().uuidString)", isDirectory: true)
        do {
            try FileManager.default.createDirectory(
                at: snapshotDirectory, withIntermediateDirectories: true)
        } catch {
            throw mapSnapshotError(error, map: mapError)
        }

        let snapshotURL = snapshotDirectory.appendingPathComponent(
            sourceURL.lastPathComponent,
            isDirectory: false
        )
        do {
            try FileManager.default.copyItem(at: sourceURL, to: snapshotURL)
            for suffix in ["-wal", "-shm"] {
                let companion = URL(
                    fileURLWithPath: sourceURL.path + suffix, isDirectory: false)
                if FileManager.default.fileExists(atPath: companion.path) {
                    let destination = URL(
                        fileURLWithPath: snapshotURL.path + suffix, isDirectory: false)
                    try FileManager.default.copyItem(at: companion, to: destination)
                }
            }
        } catch {
            try? FileManager.default.removeItem(at: snapshotDirectory)
            throw mapSnapshotError(error, map: mapError)
        }
        return (snapshotDirectory, snapshotURL)
    }

    static func openReadOnly(
        _ snapshotURL: URL,
        mapError: (ExternalImportStorageError) -> any Error
    ) throws -> OpaquePointer {
        var database: OpaquePointer?
        let rc = snapshotURL.path.withCString { path in
            sqlite3_open_v2(path, &database, SQLITE_OPEN_READONLY, nil)
        }
        guard rc == SQLITE_OK, let database else {
            let message = database.map { String(cString: sqlite3_errmsg($0)) } ?? "SQLite 错误 \(rc)"
            if let database {
                sqlite3_close(database)
            }
            throw mapError(.unreadableDatabase(message))
        }
        // Cap the read-only snapshot connection's page cache (~2 MiB) so streaming large BLOB
        // tables does not retain tens of megabytes of SQLite pages.
        _ = sqlite3_exec(database, "PRAGMA cache_size = -2000;", nil, nil, nil)
        return database
    }

    static func prepare(
        _ sql: String,
        in database: OpaquePointer,
        mapError: (ExternalImportStorageError) -> any Error
    ) throws -> OpaquePointer {
        var statement: OpaquePointer?
        let rc = sql.withCString { sqlPointer in
            sqlite3_prepare_v2(database, sqlPointer, -1, &statement, nil)
        }
        guard rc == SQLITE_OK, let statement else {
            throw mapError(.queryFailed(errorMessage(database)))
        }
        return statement
    }

    static func errorMessage(_ database: OpaquePointer) -> String {
        String(cString: sqlite3_errmsg(database))
    }

    static func stringColumn(_ statement: OpaquePointer, _ index: Int32) -> String? {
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

    static func blobColumn(_ statement: OpaquePointer, _ index: Int32) -> Data? {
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

    static func doubleColumn(_ statement: OpaquePointer, _ index: Int32) -> Double? {
        guard sqlite3_column_type(statement, index) != SQLITE_NULL else {
            return nil
        }
        return sqlite3_column_double(statement, index)
    }

    static func integerColumn(_ statement: OpaquePointer, _ index: Int32) -> Int64? {
        guard sqlite3_column_type(statement, index) != SQLITE_NULL else {
            return nil
        }
        return sqlite3_column_int64(statement, index)
    }

    static func querySingleBlob(
        statement: OpaquePointer,
        database: OpaquePointer,
        bind: (OpaquePointer) -> Void,
        mapError: (ExternalImportStorageError) -> any Error
    ) throws -> Data? {
        sqlite3_reset(statement)
        sqlite3_clear_bindings(statement)
        bind(statement)
        let rc = sqlite3_step(statement)
        if rc == SQLITE_DONE {
            sqlite3_reset(statement)
            return nil
        }
        guard rc == SQLITE_ROW else {
            sqlite3_reset(statement)
            throw mapError(.queryFailed(errorMessage(database)))
        }
        let data = blobColumn(statement, 0)
        sqlite3_reset(statement)
        return data
    }

    static func bindInt64(_ value: Int64, at index: Int32, statement: OpaquePointer) {
        sqlite3_bind_int64(statement, index, value)
    }

    static func bindText(_ value: String, at index: Int32, statement: OpaquePointer) {
        value.withCString { pointer in
            _ = sqlite3_bind_text(statement, index, pointer, -1, transientDestructor)
        }
    }

    private static func mapSnapshotError(
        _ error: Error,
        map: (ExternalImportStorageError) -> any Error
    ) -> any Error {
        let nsError = error as NSError
        if nsError.domain == NSCocoaErrorDomain,
            nsError.code == CocoaError.Code.fileReadNoSuchFile.rawValue
        {
            return map(.databaseNotFound)
        }
        if isAuthorizationError(nsError) {
            return map(.authorizationRequired)
        }
        return map(.snapshotFailed(error.localizedDescription))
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
}
