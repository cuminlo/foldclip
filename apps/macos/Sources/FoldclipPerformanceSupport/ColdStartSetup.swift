import Foundation
import FoldclipCoreBridge

@MainActor
public final class ColdStartSetup {
    private let workspace: PerfWorkspace

    public init() throws {
        let workspace = try PerfWorkspace(suitePrefix: "foldclip.perf.cold")
        self.workspace = workspace
        let seedStore = try workspace.openStore(cacheName: "seed-cache")
        try workspace.configureAndSeed(seedStore)
        seedStore.shutdown()
        workspace.removeCache(named: "seed-cache")
    }

    public func openColdStore() throws -> FoldclipStore {
        let store = try workspace.openStore(cacheName: "cold-cache-\(UUID().uuidString)")
        guard let overview = store.overview,
              overview.visibleHistory.count == Int(PerfConfig.visibleHistory)
        else {
            throw PerfError.verification("cold start did not load the expected visible history window")
        }
        return store
    }

    public func cleanUp() {
        workspace.cleanUp()
    }
}
