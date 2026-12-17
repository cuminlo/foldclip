import Foundation
import FoldclipCoreBridge

@MainActor
final class PerfWorkspace {
    let root: URL
    let preferences: LocalPreferencesStore
    private let suiteName: String
    private let defaults: UserDefaults

    init(suitePrefix: String) throws {
        let root = try PerfScratchDirectory.makePerformanceScratchDirectory()
        self.root = root
        let syncFolder = root.appendingPathComponent("sync", isDirectory: true)
        let suiteName = "\(suitePrefix).\(UUID().uuidString)"
        self.suiteName = suiteName
        guard let defaults = UserDefaults(suiteName: suiteName) else {
            throw PerfError.verification("Could not create UserDefaults suite")
        }
        self.defaults = defaults
        let preferences = LocalPreferencesStore(defaults: defaults)
        preferences.setCustomSyncFolderPath(syncFolder.path)
        self.preferences = preferences
    }

    func openStore(cacheName: String) throws -> FoldclipStore {
        try FoldclipStore(
            preferencesStore: preferences,
            cacheDirectory: root.appendingPathComponent(cacheName, isDirectory: true)
        )
    }

    func configureAndSeed(_ store: FoldclipStore) throws {
        var config = try store.config().config
        config.display.defaultVisibleHistory = PerfConfig.visibleHistory
        config.display.foldGroupSize = PerfConfig.foldGroupSize
        try store.updateConfig(config)
        for index in 0..<PerfConfig.seedClipCount {
            _ = try store.writeText(PerfConfig.seedText(index), sidecar: .disabled)
        }
    }

    func removeCache(named name: String) {
        PerfScratchDirectory.removePerformanceScratchItem(
            at: root.appendingPathComponent(name, isDirectory: true)
        )
    }

    func cleanUp() {
        defaults.removePersistentDomain(forName: suiteName)
        PerfScratchDirectory.removePerformanceScratchItem(at: root)
    }
}
