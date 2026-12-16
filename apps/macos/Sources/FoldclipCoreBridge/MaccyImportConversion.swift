import AppKit
import Foundation

extension MaccyImporter {
    // MARK: - Field conversion

    static func coreDataTimestampToUnixMillis(_ value: Double?) -> Int64? {
        guard let value, value.isFinite else { return nil }
        let millis = ((value + 978_307_200.0) * 1_000.0).rounded()
        guard millis.isFinite, millis >= 0, millis <= Double(Int64.max) else { return nil }
        return Int64(millis)
    }

    static func sidecarOption(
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
            let resolved = WorkspaceApplicationResolver.displayName(forBundleIdentifier: sourceApp)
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

    // MARK: - Payload conversion

    static func payload(
        from candidates: [ExternalImportContentCandidate<Int64>],
        loadData: (Int64) throws -> Data?
    ) async throws -> ExternalImportClipPayload? {
        try await ExternalImportConversion.payload(
            from: candidates,
            types: .maccy,
            loadData: loadData
        )
    }
}
