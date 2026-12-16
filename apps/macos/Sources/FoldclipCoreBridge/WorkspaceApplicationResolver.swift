import AppKit
import Foundation

/// Resolves local application metadata for UI display without caching large objects.
@MainActor
enum WorkspaceApplicationResolver {
    static func applicationURL(forBundleIdentifier bundleIdentifier: String) -> URL? {
        NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundleIdentifier)
    }

    static func displayName(forBundleIdentifier bundleIdentifier: String) -> String? {
        guard let appURL = applicationURL(forBundleIdentifier: bundleIdentifier) else {
            return nil
        }
        return displayName(forApplicationAt: appURL)
    }

    static func displayName(forApplicationAt appURL: URL) -> String? {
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
}
