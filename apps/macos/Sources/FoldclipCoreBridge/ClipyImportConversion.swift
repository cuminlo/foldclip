import AppKit
import Foundation

extension ClipyImporter {
    // MARK: - Field conversion

    static func unixSecondsToUnixMillis(_ seconds: Int64?) -> Int64? {
        guard let seconds, seconds > 0, seconds <= Int64.max / 1_000 else { return nil }
        return seconds * 1_000
    }

    static func sidecarOption(deviceID: String?) -> SidecarOption {
        guard let device = deviceID?.trimmingCharacters(in: .whitespacesAndNewlines),
            !device.isEmpty
        else {
            return .disabled
        }
        return .enabled(
            ClipOrigin(
                sourceApp: nil,
                sourceAppName: nil,
                device: device
            )
        )
    }

    // MARK: - Payload conversion

    static func payload(
        from candidates: [ExternalImportContentCandidate<String>],
        loadData: (String) throws -> Data?
    ) async throws -> ExternalImportClipPayload? {
        try await ExternalImportConversion.payload(
            from: candidates,
            types: .clipy,
            loadData: loadData
        )
    }
}
