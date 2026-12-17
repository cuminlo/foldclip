import AppKit
import Darwin
import Foundation
import FoldclipCoreBridge

enum PerfError: Error, CustomStringConvertible {
    case verification(String)
    case invalidScenario(String)

    var description: String {
        switch self {
        case .verification(let message):
            return message
        case .invalidScenario(let scenario):
            return "Unknown performance scenario: \(scenario)"
        }
    }
}

public enum PerfConfig {
    public static let schemaVersion = 1
    public static let thresholdRatio = 1.2
    public static let defaultIdleSeconds: Double = 600
    public static let seedClipCount = 120
    public static let visibleHistory = UInt32(20)
    public static let foldGroupSize = UInt32(10)
    public static let timingIterations = 10
    public static let timingWarmupIterations = 2

    public static func idleSeconds(
        environment: [String: String] = ProcessInfo.processInfo.environment
    ) -> Double {
        guard let raw = environment["FOLDCLIP_PERF_IDLE_SECONDS"],
              let value = Double(raw),
              value >= 0
        else {
            return defaultIdleSeconds
        }
        return value
    }

    public static func seedText(_ index: Int) -> String {
        "seed clip \(index) needle-\(index % 7) project-\(index % 13) lorem ipsum dolor sit amet consectetur adipiscing elit"
    }
}

public func currentResidentMemoryBytes() -> UInt64 {
    var info = mach_task_basic_info()
    var count = mach_msg_type_number_t(
        MemoryLayout<mach_task_basic_info>.size / MemoryLayout<natural_t>.size
    )
    let result = withUnsafeMutablePointer(to: &info) { pointer -> kern_return_t in
        pointer.withMemoryRebound(to: integer_t.self, capacity: Int(count)) { reboundPointer in
            task_info(mach_task_self_, task_flavor_t(MACH_TASK_BASIC_INFO), reboundPointer, &count)
        }
    }
    guard result == KERN_SUCCESS else { return 0 }
    return UInt64(info.resident_size)
}

enum PerfClock {
    static func milliseconds(_ operation: () throws -> Void) rethrows -> Double {
        let start = ContinuousClock.now
        try operation()
        let duration = start.duration(to: .now)
        let seconds = Double(duration.components.seconds)
        let attoseconds = Double(duration.components.attoseconds)
        return (seconds + attoseconds / 1e18) * 1000
    }

    static func medianMilliseconds(
        iterations: Int = PerfConfig.timingIterations,
        warmup: Int = PerfConfig.timingWarmupIterations,
        _ operation: () throws -> Void
    ) rethrows -> Double {
        for _ in 0..<warmup {
            try operation()
        }
        var samples: [Double] = []
        samples.reserveCapacity(iterations)
        for _ in 0..<iterations {
            samples.append(try milliseconds(operation))
        }
        samples.sort()
        let middle = samples.count / 2
        if samples.count % 2 == 0 {
            return (samples[middle - 1] + samples[middle]) / 2
        }
        return samples[middle]
    }
}

enum PerfScratchDirectory {
    static func makeTemporaryDirectory() throws -> URL {
        let url = FileManager.default.temporaryDirectory
            .appendingPathComponent("foldclip-perf-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        return url
    }

    static func removeTemporaryItem(at url: URL) {
        try? FileManager.default.removeItem(at: url)
    }
}

final class PerfAutoPaste: AutoPasteControlling {
    func autoPaste(_ request: AutoPasteRequest) -> AutoPasteOutcome {
        AutoPasteOutcome(delivery: .clipboardAndPaste, notice: nil, promotedRelativePath: nil, changeCount: 0)
    }

    func fillClipboardOnly(_ request: AutoPasteRequest) -> AutoPasteOutcome {
        AutoPasteOutcome(delivery: .clipboardOnly, notice: nil, promotedRelativePath: nil, changeCount: 0)
    }
}

final class PerfApplicationProvider: FrontmostApplicationProviding {
    var frontmostApplication: SourceApplication? = SourceApplication(
        bundleIdentifier: "com.example.editor",
        localizedName: "Editor"
    )
}

final class PerfFocusRestorer: FrontmostApplicationRestoring {
    func rememberFrontmostApplication(_ application: SourceApplication?) {}

    func restoreFrontmostApplication() -> Bool {
        true
    }
}

final class PerfScreensProvider: PanelScreenProviding {
    var panelScreens: [PanelScreen] = [
        PanelScreen(
            frame: CGRect(x: 0, y: 0, width: 1440, height: 900),
            visibleFrame: CGRect(x: 0, y: 25, width: 1440, height: 875)
        ),
    ]
}

final class PerfMouseLocationProvider: MouseLocationProviding {
    var mouseLocation: CGPoint = CGPoint(x: 720, y: 500)
}

@MainActor
public final class PerformanceFixture {
    private let root: URL
    private let suiteName: String
    private let defaults: UserDefaults
    let store: FoldclipStore
    let state: PanelNavigationState
    let controller: FloatingPanelController

    private var captureCounter = 0
    private var searchToggle = false

    public init() throws {
        let root = try PerfScratchDirectory.makeTemporaryDirectory()
        self.root = root
        let syncFolder = root.appendingPathComponent("sync", isDirectory: true)
        let cache = root.appendingPathComponent("cache", isDirectory: true)
        let suiteName = "foldclip.perf.\(UUID().uuidString)"
        self.suiteName = suiteName
        guard let defaults = UserDefaults(suiteName: suiteName) else {
            throw PerfError.verification("Could not create UserDefaults suite")
        }
        self.defaults = defaults
        let preferences = LocalPreferencesStore(defaults: defaults)
        preferences.setCustomSyncFolderPath(syncFolder.path)
        let store = try FoldclipStore(preferencesStore: preferences, cacheDirectory: cache)
        self.store = store

        var config = try store.config().config
        config.display.defaultVisibleHistory = PerfConfig.visibleHistory
        config.display.foldGroupSize = PerfConfig.foldGroupSize
        try store.updateConfig(config)
        for index in 0..<PerfConfig.seedClipCount {
            _ = try store.writeText(PerfConfig.seedText(index), sidecar: .disabled)
        }
        store.refresh()

        let state = PanelNavigationState(dataSource: PanelNavigationState.DataSource(
            searchClips: { try store.search($0) },
            searchSnippets: { try store.searchSnippets($0) },
            foldGroupClips: { try store.foldGroupClips(groupIndex: $0) }
        ))
        self.state = state

        var dependencies = FloatingPanelController.Dependencies(
            store: store,
            preferences: preferences,
            autoPaste: PerfAutoPaste(),
            frontmostApplication: PerfApplicationProvider(),
            focusRestorer: PerfFocusRestorer()
        )
        dependencies.screens = PerfScreensProvider()
        dependencies.mouseLocation = PerfMouseLocationProvider()
        dependencies.textCursor = nil
        dependencies.scheduleDelay = { _, _ in {} }
        let controller = FloatingPanelController(
            state: state,
            dependencies: dependencies,
            preview: PreviewPopoverController(contentLoader: .immediate)
        )
        self.controller = controller
        controller.syncStore()
        state.prepareForDisplay(mode: .history)
        guard !state.rows.isEmpty else {
            throw PerfError.verification("Performance fixture produced no initial rows")
        }
    }

    public func warmUpPanel() {
        controller.show(mode: .history)
        precondition(!state.rows.isEmpty, "panel open produced no rows")
        controller.hide(restoreFocus: false)
    }

    public func panelOpenIteration() {
        controller.hide(restoreFocus: false)
        controller.show(mode: .history)
        precondition(!state.rows.isEmpty, "panel open produced no rows")
    }

    public func resetSearch() {
        state.setSearchText("")
    }

    public func searchIteration() {
        let query = searchToggle ? "needle" : "clip 42"
        searchToggle.toggle()
        state.setSearchText(query)
        guard let results = state.searchResults, !results.clips.isEmpty else {
            preconditionFailure("search '\(query)' returned no clips")
        }
    }

    public func captureIteration() throws {
        captureCounter += 1
        let text = "perf copy \(captureCounter) capture-token-\(captureCounter)"
        _ = try store.capture(.text(text, .disabled))
        store.refresh()
        guard store.overview?.visibleHistory.contains(where: { $0.previewText == text }) == true else {
            throw PerfError.verification("captured clip did not appear in the visible history window")
        }
    }

    public func cleanUp() {
        controller.hide(restoreFocus: false)
        store.shutdown()
        defaults.removePersistentDomain(forName: suiteName)
        PerfScratchDirectory.removeTemporaryItem(at: root)
    }
}

@MainActor
public final class ColdStartSetup {
    private let root: URL
    private let suiteName: String
    private let defaults: UserDefaults
    private let preferences: LocalPreferencesStore

    public init() throws {
        let root = try PerfScratchDirectory.makeTemporaryDirectory()
        self.root = root
        let syncFolder = root.appendingPathComponent("sync", isDirectory: true)
        let suiteName = "foldclip.perf.cold.\(UUID().uuidString)"
        self.suiteName = suiteName
        guard let defaults = UserDefaults(suiteName: suiteName) else {
            throw PerfError.verification("Could not create UserDefaults suite")
        }
        self.defaults = defaults
        let preferences = LocalPreferencesStore(defaults: defaults)
        preferences.setCustomSyncFolderPath(syncFolder.path)
        self.preferences = preferences

        let seedCache = root.appendingPathComponent("seed-cache", isDirectory: true)
        let seedStore = try FoldclipStore(preferencesStore: preferences, cacheDirectory: seedCache)
        var config = try seedStore.config().config
        config.display.defaultVisibleHistory = PerfConfig.visibleHistory
        config.display.foldGroupSize = PerfConfig.foldGroupSize
        try seedStore.updateConfig(config)
        for index in 0..<PerfConfig.seedClipCount {
            _ = try seedStore.writeText(PerfConfig.seedText(index), sidecar: .disabled)
        }
        seedStore.shutdown()
        PerfScratchDirectory.removeTemporaryItem(at: seedCache)
    }

    public func openColdStore() throws -> FoldclipStore {
        let cache = root.appendingPathComponent("cold-cache-\(UUID().uuidString)", isDirectory: true)
        let store = try FoldclipStore(preferencesStore: preferences, cacheDirectory: cache)
        guard let overview = store.overview,
              overview.visibleHistory.count == Int(PerfConfig.visibleHistory)
        else {
            throw PerfError.verification("cold start did not load the expected visible history window")
        }
        return store
    }

    public func cleanUp() {
        defaults.removePersistentDomain(forName: suiteName)
        PerfScratchDirectory.removeTemporaryItem(at: root)
    }
}
