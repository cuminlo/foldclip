import AppKit
import Foundation
import Testing
@testable import FoldclipCoreBridge

/// Mutable clipboard snapshot so a test can play an external copy between presses.
private final class FakeSnapshot: PasteboardSnapshot {
    var changeCount: Int
    var typeIdentifiers: [String] = []

    init(changeCount: Int) {
        self.changeCount = changeCount
    }

    func string(forTypeIdentifier identifier: String) -> String? { nil }
    func data(forTypeIdentifier identifier: String) -> Data? { nil }
    func fileURLStrings() -> [String] { [] }
}

private final class FakeSnapshotProvider: PasteboardSnapshotProviding {
    let snapshot: FakeSnapshot

    init(changeCount: Int) {
        snapshot = FakeSnapshot(changeCount: changeCount)
    }

    func currentSnapshot() -> PasteboardSnapshot? { snapshot }
}

/// Stands in for AutoPasteService: records each request and emulates the clipboard write by
/// bumping the snapshot's change count and registering it as a self write.
@MainActor
private final class FakeSequentialAutoPaste: AutoPasteControlling {
    var requests: [AutoPasteRequest] = []
    var destinations: [SequentialPasteDestination] = []
    /// Delivery reported when a dispatch destination is used; `.clipboardOnly` always reports clipboard-only.
    var delivery: AutoPasteDelivery = .clipboardAndPaste
    var notice: AutoPasteNotice?
    var holdsCompletions = false
    var onWrite: ((Int) -> Void)?
    private var nextChangeCount = 100
    private var pending: [(@MainActor (AutoPasteOutcome) -> Void, AutoPasteOutcome)] = []

    var autoPasteRequests: [AutoPasteRequest] = []
    var clipboardOnlyRequests: [AutoPasteRequest] = []

    func autoPaste(_ request: AutoPasteRequest) -> AutoPasteOutcome {
        autoPasteRequests.append(request)
        return AutoPasteOutcome(delivery: .clipboardAndPaste, notice: nil, promotedRelativePath: nil, changeCount: 1)
    }

    func fillClipboardOnly(_ request: AutoPasteRequest) -> AutoPasteOutcome {
        clipboardOnlyRequests.append(request)
        return AutoPasteOutcome(delivery: .clipboardOnly, notice: nil, promotedRelativePath: nil, changeCount: 2)
    }

    func sequentialPaste(
        _ request: AutoPasteRequest,
        destination: SequentialPasteDestination,
        completion: @escaping @MainActor (AutoPasteOutcome) -> Void
    ) {
        requests.append(request)
        destinations.append(destination)
        nextChangeCount += 1
        let changeCount = nextChangeCount
        onWrite?(changeCount)
        let dispatches = destination != .clipboardOnly
        let outcome = AutoPasteOutcome(
            delivery: dispatches ? delivery : .clipboardOnly,
            notice: dispatches ? notice : .noFrontmostApplication,
            promotedRelativePath: nil,
            changeCount: changeCount
        )
        if holdsCompletions {
            pending.append((completion, outcome))
        } else {
            completion(outcome)
        }
    }

    func finishPending() {
        let completions = pending
        pending = []
        for (completion, outcome) in completions {
            completion(outcome)
        }
    }
}

@MainActor
private final class FakePanelVisibility: PanelVisibilityControlling {
    var isShown = false
    private(set) var hideCalls: [Bool] = []

    func hide(restoreFocus: Bool) {
        hideCalls.append(restoreFocus)
        isShown = false
    }
}

@MainActor
private final class FakeClock {
    var now = Date(timeIntervalSince1970: 1_000_000)

    func advance(_ seconds: TimeInterval) {
        now = now.addingTimeInterval(seconds)
    }
}

/// Store double whose candidate list and read failures a test controls directly.
@MainActor
private final class FakePasteStore: SequentialPasteStoring {
    var clips: [ClipSummary] = []
    var texts: [String: String] = [:]
    var queryError: Error?
    private(set) var queryCount = 0

    func allHistoryClips() throws -> [ClipSummary] {
        queryCount += 1
        if let queryError { throw queryError }
        return clips
    }

    func clipText(relativePath: String) throws -> String {
        guard let text = texts[relativePath] else { throw CocoaError(.fileNoSuchFile) }
        return text
    }

    func clipFilePaths(relativePath: String) throws -> [String] { [] }
    func uncachedClipImage(relativePath: String) throws -> Data { throw CocoaError(.fileNoSuchFile) }
}

@MainActor
@Suite("SequentialPasteService")
struct SequentialPasteServiceTests {
    private final class ToastRecorder {
        var messages: [ToastMessage] = []
    }

    @MainActor
    private final class Harness {
        let autoPaste = FakeSequentialAutoPaste()
        let panel = FakePanelVisibility()
        let frontmost = StubApplicationProvider()
        let snapshot: FakeSnapshotProvider
        let selfWrites = SelfWriteRegistry()
        let clock = FakeClock()
        let toasts = ToastRecorder()
        let service: SequentialPasteService

        init(store: SequentialPasteStoring, fileExists: @escaping @MainActor (String) -> Bool = { FileManager.default.fileExists(atPath: $0) }) {
            snapshot = FakeSnapshotProvider(changeCount: 1)
            service = SequentialPasteService(
                store: store,
                autoPaste: autoPaste,
                panel: panel,
                frontmostApplication: frontmost,
                pasteboard: snapshot,
                selfWrites: selfWrites,
                fileExists: fileExists,
                now: { [clock] in clock.now },
                notify: { [toasts] in toasts.messages.append($0) }
            )
            autoPaste.onWrite = { [snapshot, selfWrites] changeCount in
                snapshot.snapshot.changeCount = changeCount
                selfWrites.register(changeCount: changeCount)
            }
            // Default to another application owning keyboard focus so ⌘V is dispatched.
            frontmost.frontmostApplication = SourceApplication(bundleIdentifier: "com.example.editor", localizedName: "Editor")
        }
    }

    private struct StoreFixture {
        let root: URL
        let store: FoldclipStore
        let suiteName: String

        @MainActor
        func cleanUp() {
            store.shutdown()
            UserDefaults(suiteName: suiteName)?.removePersistentDomain(forName: suiteName)
            try? FileManager.default.removeItem(at: root)
        }
    }

    private func makeStore(_ configure: (inout LocalPreferences) -> Void = { _ in }) throws -> StoreFixture {
        let root = try TestFixtures.makeTemporaryDirectory()
        let syncFolder = root.appendingPathComponent("sync", isDirectory: true)
        let cache = root.appendingPathComponent("cache", isDirectory: true)
        let suite = TestFixtures.makeUserDefaults()
        let preferences = LocalPreferencesStore(defaults: suite.defaults)
        preferences.setCustomSyncFolderPath(syncFolder.path)
        preferences.update(configure)
        let store = try FoldclipStore(preferencesStore: preferences, cacheDirectory: cache)
        return StoreFixture(root: root, store: store, suiteName: suite.suiteName)
    }

    @Test("Each press pastes the next History Clip, newest first across text, image and file clips")
    func pastesInHistoryOrder() throws {
        let fixture = try makeStore()
        defer { fixture.cleanUp() }
        let store = fixture.store
        let older = try store.writeText("oldest")
        let png = TestFixtures.pngData()
        let image = try store.writeImage(pngData: png)
        let fileA = fixture.root.appendingPathComponent("a.txt")
        try Data("a".utf8).write(to: fileA)
        let fileClip = try store.writeFiles([fileA.path])
        try store.writeText("newest")
        let harness = Harness(store: store)

        for _ in 0..<4 {
            harness.service.trigger()
            harness.clock.advance(1)
        }

        let requests = harness.autoPaste.requests
        #expect(requests.count == 4)
        #expect(requests[0].text == "newest")
        #expect(requests[1].filePaths == [fileA.path])
        #expect(requests[1].sourceRelativePath == clipPath(fileClip))
        #expect(requests[2].imagePNGData == png)
        #expect(requests[2].sourceRelativePath == clipPath(image))
        #expect(requests[3].text == "oldest")
        #expect(requests[3].sourceRelativePath == clipPath(older))
        #expect(requests.allSatisfy { $0.isHistoryClip })
        #expect(harness.toasts.messages.isEmpty)

        harness.clock.advance(1)
        harness.service.trigger()
        #expect(harness.autoPaste.requests.count == 4)
        #expect(harness.toasts.messages == ["没有可继续粘贴的条目"])
    }

    @Test("Session snapshot is frozen: clips captured mid-session wait for a new session")
    func snapshotFrozenUntilReset() throws {
        let fixture = try makeStore()
        defer { fixture.cleanUp() }
        let store = fixture.store
        try store.writeText("first")
        try store.writeText("second")
        let harness = Harness(store: store)

        harness.service.trigger()
        #expect(harness.autoPaste.requests.map(\.text) == ["second"])

        // A new capture is written while the session is active.
        try store.writeText("third")
        harness.clock.advance(1)
        harness.service.trigger()
        #expect(harness.autoPaste.requests.map(\.text) == ["second", "first"])
        #expect(harness.toasts.messages.isEmpty)

        // An external clipboard change starts a new session that sees the new clip.
        harness.snapshot.snapshot.changeCount = 9_999
        harness.clock.advance(1)
        harness.service.trigger()
        #expect(harness.autoPaste.requests.map(\.text) == ["second", "first", "third"])
    }

    @Test("A sync auto-copy write starts the next trigger from the newest History Clip")
    func syncAutoCopyWriteRestartsSession() throws {
        let fixture = try makeStore()
        defer { fixture.cleanUp() }
        let store = fixture.store
        try store.writeText("older")
        try store.writeText("newer")
        let harness = Harness(store: store)

        harness.service.trigger()
        #expect(harness.autoPaste.requests.map(\.text) == ["newer"])

        try store.writeText("synced")
        harness.snapshot.snapshot.changeCount = 9_999
        harness.selfWrites.register(changeCount: 9_999)
        harness.service.noteExternalClipboardWrite()
        harness.clock.advance(1)
        harness.service.trigger()
        #expect(harness.autoPaste.requests.map(\.text) == ["newer", "synced"])
    }

    @Test("Own paste writes do not reset the session; presses 60 s or more apart do")
    func idleAndSelfWriteSessionRules() throws {
        let fixture = try makeStore()
        defer { fixture.cleanUp() }
        let store = fixture.store
        try store.writeText("older")
        try store.writeText("newer")
        let harness = Harness(store: store)

        harness.service.trigger()
        // The delivery itself bumped the change count and registered it as a self write.
        #expect(harness.snapshot.snapshot.changeCount == harness.autoPaste.requests.count + 100)
        #expect(harness.selfWrites.isRegistered(harness.snapshot.snapshot.changeCount))

        harness.clock.advance(59)
        harness.service.trigger()
        #expect(harness.autoPaste.requests.map(\.text) == ["newer", "older"])

        harness.clock.advance(60)
        harness.service.trigger()
        #expect(harness.autoPaste.requests.map(\.text) == ["newer", "older", "newer"])
    }

    @Test("Repeats within 250 ms are ignored without side effects")
    func debounce() throws {
        let fixture = try makeStore()
        defer { fixture.cleanUp() }
        let store = fixture.store
        try store.writeText("a")
        try store.writeText("b")
        let harness = Harness(store: store)

        harness.service.trigger()
        harness.clock.advance(0.1)
        harness.service.trigger()
        #expect(harness.autoPaste.requests.count == 1)

        harness.clock.advance(0.14)
        harness.service.trigger()
        #expect(harness.autoPaste.requests.count == 1)

        harness.clock.advance(0.01)
        harness.service.trigger()
        #expect(harness.autoPaste.requests.count == 2)
    }

    @Test("A press while ⌘V is still pending is ignored; the next press moves on once it completes")
    func pressWhileDispatching() throws {
        let fixture = try makeStore()
        defer { fixture.cleanUp() }
        let store = fixture.store
        try store.writeText("older")
        try store.writeText("newer")
        let harness = Harness(store: store)
        harness.autoPaste.holdsCompletions = true

        harness.service.trigger()
        #expect(harness.autoPaste.requests.count == 1)
        harness.clock.advance(1)
        harness.service.trigger()
        #expect(harness.autoPaste.requests.count == 1)

        harness.autoPaste.finishPending()
        harness.clock.advance(1)
        harness.service.trigger()
        #expect(harness.autoPaste.requests.map(\.text) == ["newer", "older"])
    }

    @Test("Deleted, pinned, unreadable-image and missing-file candidates are skipped in the same scan without a toast")
    func skipsUnavailableCandidates() throws {
        let fixture = try makeStore()
        defer { fixture.cleanUp() }
        let store = fixture.store
        try store.writeText("oldest")
        let pinned = try store.writeText("pinned")
        let deleted = try store.writeText("deleted")
        let pinnedImage = try store.writeImage(pngData: solidPNG(red: 255, green: 0, blue: 0))
        let deletedImage = try store.writeImage(pngData: solidPNG(red: 0, green: 255, blue: 0))
        let missingPath = fixture.root.appendingPathComponent("gone.txt")
        try Data("x".utf8).write(to: missingPath)
        let missingFileClip = try store.writeFiles([missingPath.path])
        try store.writeText("newest")
        let harness = Harness(store: store)
        // Warm the preview cache before the session; later deletions must not serve stale bytes.
        _ = try store.clipImage(relativePath: clipPath(pinnedImage))
        _ = try store.clipImage(relativePath: clipPath(deletedImage))

        harness.service.trigger()
        #expect(harness.autoPaste.requests.map(\.text) == ["newest"])

        // Now invalidate the remaining candidates before the session ends.
        try store.pin(relativePath: clipPath(pinned))
        try store.pin(relativePath: clipPath(pinnedImage))
        try store.delete(relativePath: clipPath(deleted))
        try store.delete(relativePath: clipPath(deletedImage))
        let remainingPaths = try store.clipFilePaths(relativePath: clipPath(missingFileClip))
        #expect(remainingPaths == [missingPath.path])
        try FileManager.default.removeItem(at: missingPath)
        store.refresh()

        harness.clock.advance(1)
        harness.service.trigger()
        #expect(harness.autoPaste.requests.map(\.text) == ["newest", "oldest"])
        #expect(harness.toasts.messages.isEmpty)
    }

    @Test("An empty history says there is nothing to paste")
    func emptyHistory() throws {
        let fixture = try makeStore()
        defer { fixture.cleanUp() }
        let harness = Harness(store: fixture.store)

        harness.service.trigger()

        #expect(harness.autoPaste.requests.isEmpty)
        #expect(harness.toasts.messages == ["没有可粘贴的条目"])
    }

    @Test("A scan that finds no valid candidate from the cursor reports nothing to paste")
    func scanFindsNothing() throws {
        let store = FakePasteStore()
        store.clips = [
            ClipSummary(
                id: "clip-1",
                zone: .history,
                kind: .text,
                hash: "hash-1",
                createdAtMs: 1_000,
                previewText: "gone",
                byteSize: 4,
                relativePath: "history/2026/12/17/gone.txt",
                sourceApp: nil,
                sourceAppName: nil,
                device: "Mac",
                imageWidth: nil,
                imageHeight: nil,
                thumbnailPath: nil,
                fileCount: nil,
                firstFilePath: nil
            ),
        ]
        let harness = Harness(store: store)

        harness.service.trigger()

        #expect(harness.autoPaste.requests.isEmpty)
        #expect(store.queryCount == 1)
        #expect(harness.toasts.messages == ["没有可粘贴的条目"])
    }

    @Test("Clipboard-only fallbacks keep the cursor on the same clip and surface the notice text")
    func clipboardOnlyFallbacksRetrySameClip() throws {
        let fixture = try makeStore()
        defer { fixture.cleanUp() }
        let store = fixture.store
        try store.writeText("older")
        try store.writeText("newer")
        let harness = Harness(store: store)

        harness.autoPaste.delivery = .clipboardOnly
        harness.autoPaste.notice = .autoPasteDisabled
        harness.service.trigger()
        #expect(harness.toasts.messages == ["已复制到剪贴板"])

        harness.clock.advance(1)
        harness.autoPaste.notice = .accessibilityNotGranted
        harness.service.trigger()
        #expect(harness.toasts.messages.last == ToastMessage("已复制 — 请在「系统设置 › 隐私与安全性 › 辅助功能」中允许 Foldclip 以启用自动粘贴", action: .openAccessibilitySettings))

        harness.clock.advance(1)
        harness.autoPaste.notice = .pasteDispatchFailed
        harness.service.trigger()
        #expect(harness.toasts.messages.last == "已复制 — 请按 ⌘V 粘贴")

        #expect(harness.autoPaste.requests.map(\.text) == ["newer", "newer", "newer"])

        harness.clock.advance(1)
        harness.autoPaste.delivery = .clipboardAndPaste
        harness.autoPaste.notice = nil
        harness.service.trigger()
        #expect(harness.autoPaste.requests.map(\.text) == ["newer", "newer", "newer", "newer"])
    }

    @Test("The Accessibility fallback toast offers「打开系统设置…」on every attempt and keeps the cursor")
    func accessibilityFallbackToastCarriesSettingsAction() throws {
        let fixture = try makeStore()
        defer { fixture.cleanUp() }
        let store = fixture.store
        try store.writeText("older")
        try store.writeText("newer")
        let harness = Harness(store: store)

        harness.autoPaste.delivery = .clipboardOnly
        harness.autoPaste.notice = .accessibilityNotGranted
        harness.service.trigger()
        #expect(harness.toasts.messages == [
            ToastMessage("已复制 — 请在「系统设置 › 隐私与安全性 › 辅助功能」中允许 Foldclip 以启用自动粘贴", action: .openAccessibilitySettings)
        ])

        harness.clock.advance(1)
        harness.service.trigger()
        #expect(harness.toasts.messages.count == 2)
        #expect(harness.toasts.messages.last?.action == .openAccessibilitySettings)
        #expect(harness.autoPaste.requests.map(\.text) == ["newer", "newer"])
    }

    @Test("A visible panel is hidden without focus restore and ⌘V is dispatched to the remembered app")
    func visiblePanelIsHidden() throws {
        let fixture = try makeStore()
        defer { fixture.cleanUp() }
        try fixture.store.writeText("clip")
        let harness = Harness(store: fixture.store)
        harness.panel.isShown = true
        harness.frontmost.frontmostApplication = SourceApplication(bundleIdentifier: "com.example.editor", localizedName: "Editor")

        harness.service.trigger()

        #expect(harness.panel.hideCalls == [false])
        #expect(harness.autoPaste.destinations == [.rememberedApplication])
        #expect(harness.autoPaste.requests.count == 1)
    }

    @Test("When Foldclip itself is frontmost the clipboard is only filled, without ⌘V")
    func ownApplicationFrontmost() throws {
        let fixture = try makeStore()
        defer { fixture.cleanUp() }
        try fixture.store.writeText("clip")
        let harness = Harness(store: fixture.store)
        harness.frontmost.frontmostApplication = SourceApplication(
            bundleIdentifier: Bundle.main.bundleIdentifier,
            localizedName: "Foldclip"
        )

        harness.service.trigger()

        #expect(harness.panel.hideCalls.isEmpty)
        #expect(harness.autoPaste.destinations == [.clipboardOnly])
        #expect(harness.toasts.messages == ["已复制到剪贴板"])

        harness.clock.advance(1)
        harness.service.trigger()
        #expect(harness.autoPaste.requests.count == 2)
    }

    @Test("Another frontmost application dispatches ⌘V even when the panel is hidden")
    func otherApplicationFrontmost() throws {
        let fixture = try makeStore()
        defer { fixture.cleanUp() }
        try fixture.store.writeText("clip")
        let harness = Harness(store: fixture.store)
        harness.frontmost.frontmostApplication = SourceApplication(bundleIdentifier: "com.example.editor", localizedName: "Editor")

        harness.service.trigger()

        #expect(harness.panel.hideCalls.isEmpty)
        #expect(harness.autoPaste.destinations == [.frontmostApplication])
        #expect(harness.toasts.messages.isEmpty)
    }

    @Test("A hidden panel with no frontmost application fills the clipboard only")
    func hiddenPanelWithoutFrontmostApplication() throws {
        let fixture = try makeStore()
        defer { fixture.cleanUp() }
        try fixture.store.writeText("clip")
        let harness = Harness(store: fixture.store)
        harness.frontmost.frontmostApplication = nil

        harness.service.trigger()

        #expect(harness.panel.hideCalls.isEmpty)
        #expect(harness.autoPaste.destinations == [.clipboardOnly])
        #expect(harness.toasts.messages == ["已复制到剪贴板"])
    }

    @Test("A failing history query starts no session, shows the error toast and retries on the next press")
    func queryFailure() {
        let store = FakePasteStore()
        store.queryError = CocoaError(.fileNoSuchFile)
        let harness = Harness(store: store)

        harness.service.trigger()

        #expect(harness.autoPaste.requests.isEmpty)
        #expect(harness.toasts.messages == ["找不到对应的文件或剪贴条目。"])

        store.queryError = nil
        store.clips = [makeClip("history/2026/12/17/clip.txt", text: "clip")]
        store.texts["history/2026/12/17/clip.txt"] = "clip"
        harness.clock.advance(1)
        harness.service.trigger()

        #expect(harness.autoPaste.requests.map(\.text) == ["clip"])
    }

    @MainActor
    private final class RealAutoPasteHarness {
        @MainActor
        private final class ControlState {
            var modifiersPressed = false
            var scheduledJobs: [(delay: Duration, body: @MainActor () -> Void)] = []
        }

        let clipboard = RecordingClipboardWriter()
        let dispatcher = FakePasteDispatcher()
        let focus = FakeFocusRestorer()
        let panel = FakePanelVisibility()
        let frontmost = StubApplicationProvider()
        let snapshot = FakeSnapshotProvider(changeCount: 1)
        let selfWrites = SelfWriteRegistry()
        let clock = FakeClock()
        let toasts = ToastRecorder()
        let preferences: LocalPreferencesStore
        let autoPaste: AutoPasteService
        let service: SequentialPasteService
        private let state = ControlState()

        var modifiersPressed: Bool {
            get { state.modifiersPressed }
            set { state.modifiersPressed = newValue }
        }

        init(store: SequentialPasteStoring, pollInterval: Duration = .milliseconds(15), timeout: Duration = .milliseconds(45)) {
            let defaults = TestFixtures.makeUserDefaults().defaults
            let controlState = state
            let clock = self.clock
            let toasts = self.toasts
            preferences = LocalPreferencesStore(defaults: defaults)
            preferences.update { $0.autoPasteEnabled = true }
            autoPaste = AutoPasteService(
                preferences: preferences,
                clipboard: clipboard,
                selfWrites: selfWrites,
                focusRestorer: focus,
                dispatcher: dispatcher,
                store: nil,
                isAccessibilityTrusted: { true },
                areModifierKeysPressed: { controlState.modifiersPressed },
                scheduler: { delay, body in
                    controlState.scheduledJobs.append((delay, body))
                },
                dispatchDelay: .milliseconds(40),
                modifierPollInterval: pollInterval,
                modifierReleaseTimeout: timeout
            )
            frontmost.frontmostApplication = SourceApplication(bundleIdentifier: "com.example.editor", localizedName: "Editor")
            service = SequentialPasteService(
                store: store,
                autoPaste: autoPaste,
                panel: panel,
                frontmostApplication: frontmost,
                pasteboard: snapshot,
                selfWrites: selfWrites,
                now: { clock.now },
                notify: { toasts.messages.append($0) }
            )
        }

        func stepOneJob() {
            guard !state.scheduledJobs.isEmpty else { return }
            let job = state.scheduledJobs.removeFirst()
            job.body()
        }

        func drainJobs() {
            while !state.scheduledJobs.isEmpty {
                stepOneJob()
            }
        }
    }

    @Test("Real AutoPasteService: delayed modifier release keeps isDispatching true, ignores repeats, then pastes and advances cursor")
    func realAutoPasteDelayedModifierRelease() throws {
        let fixture = try makeStore()
        defer { fixture.cleanUp() }
        try fixture.store.writeText("first")
        try fixture.store.writeText("second")
        let harness = RealAutoPasteHarness(store: fixture.store)
        harness.modifiersPressed = true

        harness.service.trigger()
        // Sync the fake snapshot to the clipboard write performed by AutoPasteService.
        harness.snapshot.snapshot.changeCount = harness.clipboard.nextChangeCount - 1
        #expect(harness.service.isDispatching)
        #expect(harness.dispatcher.dispatchCount == 0)

        // Initial dispatch delay fires while modifiers are still held.
        harness.stepOneJob()
        #expect(harness.service.isDispatching)
        #expect(harness.dispatcher.dispatchCount == 0)

        // A second trigger after debounce is ignored while waiting for release.
        harness.clock.advance(1)
        harness.service.trigger()
        #expect(harness.clipboard.texts == ["second"])

        // User releases modifiers; next poll dispatches ⌘V and advances cursor.
        harness.modifiersPressed = false
        harness.drainJobs()
        #expect(!harness.service.isDispatching)
        #expect(harness.dispatcher.dispatchCount == 1)
        #expect(harness.toasts.messages.isEmpty)

        // Next trigger pastes the older clip ("first").
        harness.clock.advance(1)
        harness.service.trigger()
        harness.drainJobs()
        #expect(harness.clipboard.texts == ["second", "first"])
        #expect(harness.dispatcher.dispatchCount == 2)
    }

    @Test("Real AutoPasteService: modifier release timeout clears isDispatching, shows toast, keeps cursor for retry")
    func realAutoPasteModifierTimeoutAllowsRetry() throws {
        let fixture = try makeStore()
        defer { fixture.cleanUp() }
        try fixture.store.writeText("first")
        try fixture.store.writeText("second")
        let harness = RealAutoPasteHarness(store: fixture.store, pollInterval: .milliseconds(20), timeout: .milliseconds(40))
        harness.modifiersPressed = true

        harness.service.trigger()
        harness.snapshot.snapshot.changeCount = harness.clipboard.nextChangeCount - 1
        harness.drainJobs()

        #expect(harness.dispatcher.dispatchCount == 0)
        #expect(!harness.service.isDispatching)
        #expect(harness.toasts.messages == ["已复制 — 请按 ⌘V 粘贴"])

        // Once modifiers are released, triggering again retries the newest clip ("second") and advances.
        harness.modifiersPressed = false
        harness.clock.advance(1)
        harness.service.trigger()
        harness.snapshot.snapshot.changeCount = harness.clipboard.nextChangeCount - 1
        harness.drainJobs()

        #expect(harness.clipboard.texts == ["second", "second"])
        #expect(harness.dispatcher.dispatchCount == 1)
        #expect(!harness.service.isDispatching)

        harness.clock.advance(1)
        harness.service.trigger()
        harness.drainJobs()
        #expect(harness.clipboard.texts == ["second", "second", "first"])
        #expect(harness.dispatcher.dispatchCount == 2)
    }

    private func solidPNG(red: UInt8, green: UInt8, blue: UInt8) -> Data {
        let rep = NSBitmapImageRep(
            bitmapDataPlanes: nil,
            pixelsWide: 2,
            pixelsHigh: 2,
            bitsPerSample: 8,
            samplesPerPixel: 4,
            hasAlpha: true,
            isPlanar: false,
            colorSpaceName: .deviceRGB,
            bytesPerRow: 0,
            bitsPerPixel: 0
        )!
        let color = NSColor(
            deviceRed: CGFloat(red) / 255,
            green: CGFloat(green) / 255,
            blue: CGFloat(blue) / 255,
            alpha: 1
        )
        for x in 0..<2 {
            for y in 0..<2 {
                rep.setColor(color, atX: x, y: y)
            }
        }
        return rep.representation(using: .png, properties: [:])!
    }

    private func clipPath(_ outcome: ClipWriteOutcome) -> String {
        guard case let .written(summary) = outcome else {
            Issue.record("expected a written clip")
            return ""
        }
        return summary.relativePath
    }

    private func makeClip(_ relativePath: String, text: String) -> ClipSummary {
        ClipSummary(
            id: relativePath,
            zone: .history,
            kind: .text,
            hash: text,
            createdAtMs: 1_000,
            previewText: text,
            byteSize: UInt64(text.utf8.count),
            relativePath: relativePath,
            sourceApp: nil,
            sourceAppName: nil,
            device: "Mac",
            imageWidth: nil,
            imageHeight: nil,
            thumbnailPath: nil,
            fileCount: nil,
            firstFilePath: nil
        )
    }
}
