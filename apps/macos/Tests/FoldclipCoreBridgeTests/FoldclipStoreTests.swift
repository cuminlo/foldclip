import AppKit
import Foundation
import Testing
import FoldclipCoreBridge

@MainActor
@Suite("FoldclipStore")
struct FoldclipStoreTests {
    private struct Fixture {
        let root: URL
        let folderA: URL
        let folderB: URL
        let cache: URL
        let preferences: LocalPreferencesStore
        let suiteName: String
    }

    private func makeFixture() throws -> Fixture {
        let root = try TestFixtures.makeTemporaryDirectory()
        let folderA = root.appendingPathComponent("sync-a", isDirectory: true)
        let folderB = root.appendingPathComponent("sync-b", isDirectory: true)
        let cache = root.appendingPathComponent("cache", isDirectory: true)
        let suite = TestFixtures.makeUserDefaults()
        let preferences = LocalPreferencesStore(defaults: suite.defaults)
        preferences.setCustomSyncFolderPath(folderA.path)
        return Fixture(root: root, folderA: folderA, folderB: folderB, cache: cache, preferences: preferences, suiteName: suite.suiteName)
    }

    private func cleanUp(_ fixture: Fixture, _ store: FoldclipStore?) {
        store?.shutdown()
        UserDefaults(suiteName: fixture.suiteName)?.removePersistentDomain(forName: fixture.suiteName)
        try? FileManager.default.removeItem(at: fixture.root)
    }

    @Test("Opens the configured folder on first launch, auto-creating it, with the Local Cache outside it")
    func opensAndInitializesWithoutWizard() throws {
        let fixture = try makeFixture()
        let store = try FoldclipStore(preferencesStore: fixture.preferences, cacheDirectory: fixture.cache)
        defer { cleanUp(fixture, store) }

        #expect(store.isEngineOpen)
        #expect(store.syncFolderPath == fixture.folderA.path)
        #expect(store.overview?.visibleHistory.isEmpty == true)
        #expect(store.stats?.historyCount == 0)
        #expect(FileManager.default.fileExists(atPath: fixture.cache.appendingPathComponent("index.db").path))
        var isDirectory: ObjCBool = false
        #expect(FileManager.default.fileExists(atPath: fixture.folderA.appendingPathComponent("history").path, isDirectory: &isDirectory) && isDirectory.boolValue)
        #expect(FoldclipStore.defaultCacheDirectory.lastPathComponent == "com.foldclip.app")
        #expect(FoldclipStore.defaultCacheDirectory.path.hasPrefix(FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0].path))
    }

    @Test("Switching the Sync Folder leaves the old folder untouched, rebuilds the Local Cache and persists the choice")
    func switchSyncFolder() throws {
        let fixture = try makeFixture()
        let store = try FoldclipStore(preferencesStore: fixture.preferences, cacheDirectory: fixture.cache)
        defer { cleanUp(fixture, store) }

        try store.writeText("alpha", sidecar: .enabled(ClipOrigin(sourceApp: "com.apple.finder", sourceAppName: "Finder", device: "Mac")))
        let filesInA = try TestFixtures.relativeFiles(in: fixture.folderA)
        #expect(filesInA.contains { $0.hasSuffix(".txt") })
        #expect(filesInA.contains { $0.hasSuffix(".meta.toml") })
        let indexDB = fixture.cache.appendingPathComponent("index.db")
        try FileManager.default.removeItem(at: indexDB)

        try store.switchSyncFolder(to: fixture.folderB.path)

        #expect(store.syncFolderPath == fixture.folderB.path)
        #expect(fixture.preferences.preferences.customSyncFolderPath == fixture.folderB.path)
        #expect(FileManager.default.fileExists(atPath: indexDB.path))
        #expect(try TestFixtures.relativeFiles(in: fixture.folderA) == filesInA)
        #expect(store.overview?.visibleHistory.isEmpty == true)
        #expect(store.lastError == nil)

        let written = try store.writeText("beta")
        guard case let .written(beta) = written else {
            Issue.record("expected written, got \(written)")
            return
        }
        #expect(beta.relativePath.hasPrefix("history/"))
        #expect(try TestFixtures.relativeFiles(in: fixture.folderB).contains(beta.relativePath))
        #expect(try TestFixtures.relativeFiles(in: fixture.folderA) == filesInA)
        #expect(try store.search("beta").clips.map(\.relativePath) == [beta.relativePath])
        #expect(try store.search("alpha").clips.isEmpty)
    }

    @Test("Switching to the same folder is a no-op and switching back to nil resolves the core default")
    func switchToSameFolderAndDefault() throws {
        let fixture = try makeFixture()
        let store = try FoldclipStore(preferencesStore: fixture.preferences, cacheDirectory: fixture.cache)
        defer { cleanUp(fixture, store) }
        try store.writeText("alpha")

        try store.switchSyncFolder(to: fixture.folderA.path + "/")
        #expect(store.syncFolderPath == fixture.folderA.path)
        #expect(try store.search("alpha").clips.count == 1)

        let previous = store.syncFolderPath
        try store.switchSyncFolder(to: nil)
        #expect(store.syncFolderPath != previous)
        #expect(store.syncFolderPath == (try resolveSyncFolderPath(explicit: nil)))
        #expect(fixture.preferences.preferences.customSyncFolderPath == nil)
    }

    @Test("A failing switch keeps the previous folder usable and surfaces the error")
    func failingSwitchRestoresPreviousFolder() throws {
        let fixture = try makeFixture()
        let store = try FoldclipStore(preferencesStore: fixture.preferences, cacheDirectory: fixture.cache)
        defer { cleanUp(fixture, store) }
        try store.writeText("alpha")
        let blocker = fixture.root.appendingPathComponent("blocker")
        try Data().write(to: blocker)
        let impossible = blocker.appendingPathComponent("nested", isDirectory: true)

        #expect(throws: (any Error).self) {
            try store.switchSyncFolder(to: impossible.path)
        }
        #expect(store.isEngineOpen)
        #expect(store.syncFolderPath == fixture.folderA.path)
        #expect(store.lastError?.isEmpty == false)
        #expect(fixture.preferences.preferences.customSyncFolderPath == fixture.folderA.path)
        #expect(try store.search("alpha").clips.count == 1)
    }

    @Test("Rebuilding the Local Cache recreates index.db and thumbnails and keeps the folder queryable")
    func rebuildLocalCache() async throws {
        let fixture = try makeFixture()
        let store = try FoldclipStore(preferencesStore: fixture.preferences, cacheDirectory: fixture.cache)
        defer { cleanUp(fixture, store) }

        guard case let .written(text) = try store.writeText("needle left behind for search") else {
            Issue.record("expected written")
            return
        }
        let written = try store.writeImage(pngData: TestFixtures.pngData())
        guard case let .written(image) = written else {
            Issue.record("expected written, got \(written)")
            return
        }
        // Thumbnails are rendered in the background by the core during Reconcile.
        let thumbnail = try await store.awaitThumbnail(hash: image.hash)
        #expect(FileManager.default.fileExists(atPath: thumbnail))
        for item in try FileManager.default.contentsOfDirectory(at: fixture.cache, includingPropertiesForKeys: nil) {
            try FileManager.default.removeItem(at: item)
        }
        #expect(try FileManager.default.contentsOfDirectory(atPath: fixture.cache.path).isEmpty)

        try store.rebuildLocalCache()

        #expect(store.syncFolderPath == fixture.folderA.path)
        #expect(FileManager.default.fileExists(atPath: fixture.cache.appendingPathComponent("index.db").path))
        #expect(try await store.awaitThumbnail(hash: image.hash) == thumbnail)
        #expect(FileManager.default.fileExists(atPath: thumbnail))
        let found = try store.search("needle")
        #expect(found.clips.map(\.relativePath) == [text.relativePath])
        #expect(store.overview?.visibleHistory.map(\.relativePath) == [image.relativePath, text.relativePath])
        #expect(TestFixtures.isPNG(try store.clipImage(relativePath: image.relativePath)))
    }

    @Test("Reconcile indexes a clip that arrived from another device and events reach the UI state")
    func reconcileAfterExternalChange() async throws {
        let fixture = try makeFixture()
        let store = try FoldclipStore(preferencesStore: fixture.preferences, cacheDirectory: fixture.cache)
        defer { cleanUp(fixture, store) }

        let external = fixture.folderA.appendingPathComponent("history/2026-01-02/030405000_deadbeef.txt")
        try FileManager.default.createDirectory(at: external.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data("external drop".utf8).write(to: external)

        try store.reconcile()
        #expect(try store.search("external").clips.map(\.relativePath) == ["history/2026-01-02/030405000_deadbeef.txt"])

        try store.writeText("local clip")
        for _ in 0..<200 where store.overview?.visibleHistory.count ?? 0 < 2 {
            try await Task.sleep(for: .milliseconds(10))
        }
        #expect(store.overview?.visibleHistory.count == 2)
        #expect(store.stats?.historyCount == 2)
    }

    @Test("Sync auto-copy candidates reach the store callback only for runtime external clips")
    func syncAutoCopyCandidatesOnlyForRuntimeExternalClips() async throws {
        let fixture = try makeFixture()
        let baseline = fixture.folderA.appendingPathComponent("history/2026-01-01/010203000_feedface.txt")
        try FileManager.default.createDirectory(at: baseline.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data("startup baseline".utf8).write(to: baseline)

        let store = try FoldclipStore(preferencesStore: fixture.preferences, cacheDirectory: fixture.cache)
        defer { cleanUp(fixture, store) }
        var candidates: [(path: String, createdAtMs: Int64, kind: ClipKind)] = []
        store.onSyncAutoCopyCandidate = { path, createdAtMs, kind in
            candidates.append((path, createdAtMs, kind))
        }

        try store.reconcile()
        try await Task.sleep(for: .milliseconds(50))
        #expect(candidates.isEmpty)
        #expect(try store.search("startup baseline").clips.count == 1)

        let external = fixture.folderA.appendingPathComponent("history/2026-01-02/030405000_deadbeef.txt")
        try FileManager.default.createDirectory(at: external.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data("runtime synced drop".utf8).write(to: external)
        try store.reconcile()
        for _ in 0..<200 where candidates.isEmpty {
            try await Task.sleep(for: .milliseconds(10))
        }
        #expect(try store.search("runtime synced drop").clips.count == 1)
        #expect(
            store.overview?.visibleHistory.map(\.relativePath)
                .contains("history/2026-01-02/030405000_deadbeef.txt") == true
        )
        #expect(candidates.count == 1)
        #expect(candidates.first?.path == "history/2026-01-02/030405000_deadbeef.txt")
        #expect(candidates.first?.createdAtMs == 1_767_323_045_000)
        #expect(candidates.first?.kind == .text)

        try store.writeText("local clip")
        try await Task.sleep(for: .milliseconds(100))
        #expect(candidates.count == 1)
    }

    @Test("Background requestReconcile and system wake notification index external changes without blocking")
    func backgroundRequestReconcileAndWakeObserver() async throws {
        let fixture = try makeFixture()
        let store = try FoldclipStore(preferencesStore: fixture.preferences, cacheDirectory: fixture.cache)
        defer { cleanUp(fixture, store) }

        let wakeCenter = NotificationCenter()
        var wakeTriggerCount = 0
        let observer = SystemWakeReconcileObserver(notificationCenter: wakeCenter) {
            wakeTriggerCount += 1
            store.requestReconcile()
        }
        observer.start()
        defer { observer.stop() }

        let external = fixture.folderA.appendingPathComponent("history/2099-01-03/040506000_facefeed.txt")
        try FileManager.default.createDirectory(at: external.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data("wake reconciled payload".utf8).write(to: external)

        wakeCenter.post(name: NSWorkspace.didWakeNotification, object: nil)
        for _ in 0..<200 where store.overview?.visibleHistory.isEmpty ?? true {
            try await Task.sleep(for: .milliseconds(10))
        }
        #expect(wakeTriggerCount == 1)
        #expect(try store.search("wake reconciled").clips.map(\.relativePath) == ["history/2099-01-03/040506000_facefeed.txt"])
    }

    @Test("Pin, unpin, delete and clear history update the summary state")
    func pinDeleteClear() throws {
        let fixture = try makeFixture()
        let store = try FoldclipStore(preferencesStore: fixture.preferences, cacheDirectory: fixture.cache)
        defer { cleanUp(fixture, store) }
        guard case let .written(clip) = try store.writeText("keep me"),
              case let .written(other) = try store.writeText("delete me") else {
            Issue.record("expected written")
            return
        }

        // Pinning moves the file under `pinned/`; the clip is addressed by its new path from then on.
        let pinned = try store.pin(relativePath: clip.relativePath)
        #expect(pinned.fromRelativePath == clip.relativePath)
        #expect(pinned.toRelativePath.hasPrefix("pinned/"))
        store.refresh()
        #expect(store.overview?.pinned.map(\.relativePath) == [pinned.toRelativePath])
        #expect(store.overview?.visibleHistory.map(\.relativePath) == [other.relativePath])

        let unpinned = try store.unpin(relativePath: pinned.toRelativePath)
        #expect(unpinned.fromRelativePath == pinned.toRelativePath)
        #expect(unpinned.toRelativePath.hasPrefix("history/"))
        store.refresh()
        #expect(store.overview?.pinned.isEmpty == true)
        #expect(store.overview?.visibleHistory.count == 2)

        try store.delete(relativePath: other.relativePath)
        store.refresh()
        #expect(store.overview?.visibleHistory.map(\.relativePath) == [unpinned.toRelativePath])

        let report = try store.clearHistory()
        store.refresh()
        #expect(report.clipsRemoved == 1)
        #expect(store.overview?.visibleHistory.isEmpty == true)
    }

    @Test("History search includes Snippets only when the preference is on")
    func searchScopeFollowsPreference() throws {
        let fixture = try makeFixture()
        let store = try FoldclipStore(preferencesStore: fixture.preferences, cacheDirectory: fixture.cache)
        defer { cleanUp(fixture, store) }

        let group = try store.createSnippetGroup(CreateSnippetGroupRequest(name: "Work", order: nil, enabled: true))
        _ = try store.createSnippet(CreateSnippetRequest(groupId: group.id, title: "Deploy", body: "npm run deploy", order: nil, enabled: true))
        try store.writeText("deploy notes")
        store.refresh()
        #expect(store.snippetGroups.map(\.id) == [group.id])
        #expect(store.snippets.count == 1)

        #expect(try store.search("deploy").clips.count == 1)
        #expect(try store.search("deploy").snippets.isEmpty)
        #expect(try store.searchSnippets("deploy").snippets.count == 1)

        fixture.preferences.update { $0.includeSnippetsInHistorySearch = true }
        #expect(try store.search("deploy").snippets.count == 1)
        #expect(try store.search("deploy").clips.count == 1)
    }

    @Test("Image bytes are cached in memory and released by trimMemory")
    func imageCacheAndTrim() throws {
        let fixture = try makeFixture()
        let store = try FoldclipStore(preferencesStore: fixture.preferences, cacheDirectory: fixture.cache)
        defer { cleanUp(fixture, store) }
        guard case let .written(image) = try store.writeImage(pngData: TestFixtures.pngData()) else {
            Issue.record("expected written")
            return
        }

        let first = try store.clipImage(relativePath: image.relativePath)
        #expect(store.cachedImageCount == 1)
        #expect(try store.clipImage(relativePath: image.relativePath) == first)
        #expect(store.cachedImageCount == 1)

        store.trimMemory()
        #expect(store.cachedImageCount == 0)
        #expect(store.lastMemoryTrimDate != nil)
        #expect(try store.clipImage(relativePath: image.relativePath) == first)
    }

    @Test("Memory is trimmed after the panel has been hidden and the app inactive past the threshold")
    func inactivityTrimsMemory() async throws {
        let fixture = try makeFixture()
        let store = try FoldclipStore(preferencesStore: fixture.preferences, cacheDirectory: fixture.cache, inactivityThreshold: 0.05)
        defer { cleanUp(fixture, store) }
        try store.writeText("clip")
        store.noteApplicationBecameActive()
        try await Task.sleep(for: .milliseconds(120))
        #expect(store.lastMemoryTrimDate == nil)

        store.notePanelHidden()
        store.noteApplicationBecameInactive()
        for _ in 0..<200 where store.lastMemoryTrimDate == nil {
            try await Task.sleep(for: .milliseconds(10))
        }
        let firstTrim = store.lastMemoryTrimDate
        #expect(firstTrim != nil)

        store.notePanelShown()
        store.noteApplicationBecameActive()
        store.noteApplicationBecameInactive()
        store.notePanelHidden()
        store.notePanelShown()
        try await Task.sleep(for: .milliseconds(150))
        #expect(store.lastMemoryTrimDate == firstTrim)
    }

    @Test("ApplicationActivityObserver ignores workspace activation of other apps and responds to own app activation")
    func activityObserverIgnoresWorkspaceActivation() async throws {
        let fixture = try makeFixture()
        let store = try FoldclipStore(preferencesStore: fixture.preferences, cacheDirectory: fixture.cache, inactivityThreshold: 0.05)
        defer { cleanUp(fixture, store) }

        let appCenter = NotificationCenter()
        let workspaceCenter = NotificationCenter()
        let observer = ApplicationActivityObserver(
            notificationCenter: appCenter,
            onBecomeActive: { store.noteApplicationBecameActive() },
            onBecomeInactive: { store.noteApplicationBecameInactive() }
        )
        observer.start()
        defer { observer.stop() }

        store.noteApplicationBecameInactive()
        store.notePanelHidden()
        // Switching to another app posts NSWorkspace.didActivateApplicationNotification, which
        // must never cancel our inactivity memory trim timer.
        workspaceCenter.post(name: NSWorkspace.didActivateApplicationNotification, object: nil)
        for _ in 0..<200 where store.lastMemoryTrimDate == nil {
            try await Task.sleep(for: .milliseconds(10))
        }
        let firstTrim = store.lastMemoryTrimDate
        #expect(firstTrim != nil)

        appCenter.post(name: NSApplication.didBecomeActiveNotification, object: nil)
        try await Task.sleep(for: .milliseconds(120))
        #expect(store.lastMemoryTrimDate == firstTrim)

        appCenter.post(name: NSApplication.didResignActiveNotification, object: nil)
        for _ in 0..<200 where store.lastMemoryTrimDate == firstTrim {
            try await Task.sleep(for: .milliseconds(10))
        }
        #expect(store.lastMemoryTrimDate != firstTrim)
    }

    @Test("StartupBootstrap surfaces initialization failure to the failure handler instead of swallowing it")
    func startupBootstrapSurfacesFailure() {
        var capturedError: Error?
        let failed: Int? = StartupBootstrap.run(
            makeServices: { throw FoldclipStoreError.engineNotOpen },
            onFailure: { capturedError = $0 }
        )
        #expect(failed == nil)
        #expect(capturedError as? FoldclipStoreError == .engineNotOpen)

        var successFailureCount = 0
        let succeeded = StartupBootstrap.run(
            makeServices: { 42 },
            onFailure: { _ in successFailureCount += 1 }
        )
        #expect(succeeded == 42)
        #expect(successFailureCount == 0)
    }

    @Test("updateConfig refreshes the overview at once: a smaller visible window folds the rest")
    func updateConfigRefreshesOverview() throws {
        let fixture = try makeFixture()
        let store = try FoldclipStore(preferencesStore: fixture.preferences, cacheDirectory: fixture.cache)
        defer { cleanUp(fixture, store) }
        for text in ["one", "two", "three"] {
            _ = try store.writeText(text)
        }
        store.refresh()
        #expect(store.overview?.visibleHistory.count == 3)

        var config = try store.config().config
        config.display.defaultVisibleHistory = 1
        try store.updateConfig(config)

        // No refresh() here: the overview the panel observes must already follow config.toml.
        #expect(store.overview?.visibleHistory.count == 1)
        #expect(store.overview?.foldGroups.map(\.count) == [2])
    }

    @Test("A SnippetsChanged event also refreshes the Snippet counts in stats")
    func snippetsChangedRefreshesStats() async throws {
        let fixture = try makeFixture()
        let store = try FoldclipStore(preferencesStore: fixture.preferences, cacheDirectory: fixture.cache)
        defer { cleanUp(fixture, store) }
        let group = try store.createSnippetGroup(CreateSnippetGroupRequest(name: "Work", order: nil, enabled: true))
        _ = try store.createSnippet(CreateSnippetRequest(groupId: group.id, title: "Deploy", body: "npm run deploy", order: nil, enabled: true))

        for _ in 0..<200 where store.snippets.isEmpty {
            try await Task.sleep(for: .milliseconds(10))
        }
        #expect(store.snippets.count == 1)
        #expect(store.stats?.snippetCount == 1)
        #expect(store.stats?.snippetGroupCount == 1)
    }

    @Test("A closed store reports engineNotOpen instead of crashing")
    func closedStoreErrors() throws {
        let fixture = try makeFixture()
        let store = try FoldclipStore(preferencesStore: fixture.preferences, cacheDirectory: fixture.cache)
        defer { cleanUp(fixture, nil) }
        store.shutdown()
        #expect(store.isEngineOpen == false)
        #expect(store.syncFolderPath == nil)
        #expect(throws: FoldclipStoreError.engineNotOpen) {
            _ = try store.search("x")
        }
        #expect(throws: (any Error).self) {
            try store.rebuildLocalCache()
        }
        try store.open()
        #expect(store.isEngineOpen)
        #expect(store.syncFolderPath == fixture.folderA.path)
    }

    @Test("CoreError and missing-file CocoaError map to user-facing Simplified Chinese messages")
    func userFacingErrorMessages() {
        #expect(FoldclipStore.userFacingErrorMessage(for: CoreError.NotFound(message: "clip.txt")) == "未找到目标项目：clip.txt")
        #expect(FoldclipStore.userFacingErrorMessage(for: CoreError.InvalidImage(message: "bad header")) == "无法解码该图片。")
        #expect(FoldclipStore.userFacingErrorMessage(for: CoreError.PayloadTooLarge(kind: .text, byteSize: 5_000_000, maxBytes: 2_097_152)).contains("文本"))
        #expect(FoldclipStore.userFacingErrorMessage(for: CoreError.LocalCache(message: "sqlite busy")) == "本机缓存读写失败：sqlite busy")
        #expect(FoldclipStore.userFacingErrorMessage(for: CocoaError(.fileNoSuchFile)) == "找不到对应的文件或剪贴条目。")
        #expect(FoldclipStore.userFacingErrorMessage(for: FoldclipStoreError.engineNotOpen) == "同步文件夹尚未打开。")
    }

    @Test("File Clip writes stay out of Sync Folder, support search, promote, delete, and cache rebuild")
    func fileClipEndToEndInStore() throws {
        let fixture = try makeFixture()
        let store = try FoldclipStore(preferencesStore: fixture.preferences, cacheDirectory: fixture.cache)
        defer { cleanUp(fixture, store) }

        let initialSyncFiles = try TestFixtures.relativeFiles(in: fixture.folderA)
        let outcome = try store.writeFiles(["/tmp/alpha.txt", "/tmp/beta.png"])
        guard case let .written(written) = outcome else {
            Issue.record("expected written outcome")
            return
        }
        #expect(written.kind == .file)
        #expect(try TestFixtures.relativeFiles(in: fixture.folderA) == initialSyncFiles)
        #expect(try store.clipFilePaths(relativePath: written.relativePath) == ["/tmp/alpha.txt", "/tmp/beta.png"])

        store.refresh()
        #expect(store.overview?.visibleHistory.first?.kind == .file)
        #expect(store.overview?.visibleHistory.first?.fileCount == 2)
        #expect(try store.search("beta.png").clips.count == 1)
        #expect(try store.search("tmp").clips.count == 1)

        #expect(throws: (any Error).self) {
            try store.pin(relativePath: written.relativePath)
        }

        try store.delete(relativePath: written.relativePath)
        store.refresh()
        #expect(store.overview?.visibleHistory.isEmpty == true)

        _ = try store.writeFiles(["/tmp/ephemeral.txt"])
        store.refresh()
        #expect(store.overview?.visibleHistory.count == 1)
        try store.rebuildLocalCache()
        #expect(store.overview?.visibleHistory.isEmpty == true)
    }

    @MainActor
    @Test("Legacy explicit promoteOnPaste=false migrates once into shared config and clears the pending local flag")
    func migratesLegacyPromoteFalseIntoSyncConfig() throws {
        let fixture = try makeFixture()
        var store: FoldclipStore?
        defer { cleanUp(fixture, store) }
        let suite = try #require(UserDefaults(suiteName: fixture.suiteName))
        let legacy = """
        {"schemaVersion": 2, "customSyncFolderPath": "\(fixture.folderA.path)", "promoteOnPaste": false}
        """
        suite.set(Data(legacy.utf8), forKey: LocalPreferences.defaultsKey)

        let preferences = LocalPreferencesStore(defaults: suite)
        #expect(preferences.preferences.schemaVersion == 2)
        #expect(preferences.preferences.hasPendingPromoteOnPasteMigration)

        store = try FoldclipStore(preferencesStore: preferences, cacheDirectory: fixture.cache)
        let opened = try #require(store)
        #expect(try opened.config().config.history.moveToTopOnPaste == false)
        #expect(preferences.preferences.schemaVersion == 3)
        #expect(!preferences.preferences.hasPendingPromoteOnPasteMigration)

        let persisted = try #require(suite.data(forKey: LocalPreferences.defaultsKey))
        let json = try #require(try JSONSerialization.jsonObject(with: persisted) as? [String: Any])
        #expect(json["schemaVersion"] as? Int == 3)
        #expect(json["promoteOnPaste"] == nil)
    }

    @MainActor
    @Test("Existing shared move_to_top_on_paste=false wins over a legacy default or true local value")
    func migrationKeepsExistingSharedConfig() throws {
        let fixture = try makeFixture()
        defer { cleanUp(fixture, nil) }
        let suite = try #require(UserDefaults(suiteName: fixture.suiteName))
        let seedStore = try FoldclipStore(
            preferencesStore: fixture.preferences,
            cacheDirectory: fixture.root.appendingPathComponent("seed-cache", isDirectory: true)
        )
        var config = try seedStore.config().config
        config.history.moveToTopOnPaste = false
        _ = try seedStore.updateConfig(config)
        seedStore.shutdown()

        for legacyValue in [nil, true] as [Bool?] {
            let legacy = legacyValue.map { ",\"promoteOnPaste\":\($0)" } ?? ""
            let jsonText = "{\"schemaVersion\":2,\"customSyncFolderPath\":\"\(fixture.folderA.path)\"\(legacy)}"
            suite.set(Data(jsonText.utf8), forKey: LocalPreferences.defaultsKey)
            let preferences = LocalPreferencesStore(defaults: suite)
            let store = try FoldclipStore(preferencesStore: preferences, cacheDirectory: fixture.cache)
            defer { store.shutdown() }
            #expect(try store.config().config.history.moveToTopOnPaste == false)
            #expect(preferences.preferences.schemaVersion == 3)
            #expect(!preferences.preferences.hasPendingPromoteOnPasteMigration)
        }
    }
}

enum TestError: Error {
    case timedOut(String)
}

extension FoldclipStore {
    /// Waits (bounded) for the core's background thumbnail generation to finish.
    func awaitThumbnail(hash: String) async throws -> String {
        for _ in 0..<300 {
            if let path = try thumbnailPath(hash: hash), FileManager.default.fileExists(atPath: path) {
                return path
            }
            try await Task.sleep(for: .milliseconds(10))
        }
        throw TestError.timedOut("thumbnail for \(hash)")
    }
}

@Suite("Architecture guard")
struct ArchitectureGuardTests {
    @Test("Swift sources never scan or parse the Sync Folder themselves")
    func swiftSideNeverScansSyncFolder() throws {
        let testsDirectory = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
        let sourcesDirectory = testsDirectory.deletingLastPathComponent().deletingLastPathComponent().appendingPathComponent("Sources")
        let enumerator = try #require(FileManager.default.enumerator(at: sourcesDirectory, includingPropertiesForKeys: nil))
        var sourceFiles: [URL] = []
        for case let url as URL in enumerator where url.pathExtension == "swift" && !url.path.contains("/Generated/") {
            sourceFiles.append(url)
        }
        #expect(sourceFiles.count >= 5)

        // The Swift side must not build Sync Folder paths or know the clip metadata format.
        let forbiddenLiterals = ["\"history/", "\"pinned/", "\"snippets/", ".meta.toml", "created_at_ms", "schema = 1"]
        // File system access is only allowed where the Local Cache is wiped, measured or its location
        // resolved, where the external importers probe/snapshot the user's external database, or
        // where local-only File Clips stat user-referenced paths for existence, metadata, or icons.
        let allowedDeclarations: Set<String> = [
            "wipeLocalCache",
            "defaultCacheDirectory",
            "localCacheByteCount",
            "defaultDatabaseURLs",
            "detectDatabase",
            "withSnapshot",
            "withSnapshotAsync",
            "prepareSnapshot",
            "defaultFileExists",
            "inspectFileMetadata",
            "fileIcon",
        ]
        // Scratch-directory lifecycle is confined to the performance support helper.
        let allowedFileDeclarations: [String: Set<String>] = [
            "PerfScratchDirectory.swift": [
                "makePerformanceScratchDirectory",
                "removePerformanceScratchItem",
            ],
        ]

        for file in sourceFiles {
            let source = try String(contentsOf: file, encoding: .utf8)
            for literal in forbiddenLiterals where source.contains(literal) {
                Issue.record("\(file.lastPathComponent) hard-codes Sync Folder layout: \(literal)")
            }
            var currentDeclaration = ""
            let fileDeclarations = allowedFileDeclarations[file.lastPathComponent] ?? []
            for line in source.components(separatedBy: "\n") {
                if let name = declarationName(in: line) {
                    currentDeclaration = name
                }
                let touchesFileSystem = line.contains("FileManager") || line.contains("enumerator(") || line.contains("contentsOfDirectory(")
                if touchesFileSystem
                    && !allowedDeclarations.contains(currentDeclaration)
                    && !fileDeclarations.contains(currentDeclaration) {
                    Issue.record("\(file.lastPathComponent): `\(currentDeclaration)` touches the file system directly — \(line.trimmingCharacters(in: .whitespaces))")
                }
            }
        }
    }

    @Test("PanelRowView never uses row-level shadow, blur, or animations")
    func panelRowViewNeverUsesExpensiveModifiers() throws {
        let testsDirectory = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
        let floatingPanelView = testsDirectory
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .appendingPathComponent("Sources/FoldclipCoreBridge/FloatingPanelView.swift")
        let source = try String(contentsOf: floatingPanelView, encoding: .utf8)
        let lines = source.components(separatedBy: "\n")
        let startIndex = try #require(lines.firstIndex { $0.contains("struct PanelRowView") })

        var braceDepth = 0
        var opened = false
        var rowLines: [String] = []
        for line in lines[startIndex...] {
            rowLines.append(line)
            for char in line {
                if char == "{" {
                    braceDepth += 1
                    opened = true
                } else if char == "}" {
                    braceDepth -= 1
                }
            }
            if opened && braceDepth == 0 {
                break
            }
        }
        #expect(opened && braceDepth == 0)

        let forbiddenPatterns = [".shadow(", ".blur(", ".animation(", "withAnimation"]
        for line in rowLines {
            let trimmed = line.trimmingCharacters(in: .whitespaces)
            guard !trimmed.hasPrefix("//") else { continue }
            for pattern in forbiddenPatterns where trimmed.contains(pattern) {
                Issue.record("FloatingPanelView.swift PanelRowView uses forbidden row-level modifier `\(pattern)` — \(trimmed)")
            }
        }
    }

    /// Name of the type member declared on `line` (indentation ≤ 4 spaces), if any.
    private func declarationName(in line: String) -> String? {
        let indent = line.prefix { $0 == " " }.count
        guard indent <= 4 else { return nil }
        let trimmed = line.trimmingCharacters(in: .whitespaces)
        let modifiers: Set<String> = ["public", "private", "fileprivate", "internal", "nonisolated", "static", "override", "final", "open", "lazy", "weak"]
        for keyword in ["func ", "static let ", "static var ", "let ", "var ", "init("] {
            guard let range = trimmed.range(of: keyword) else { continue }
            let prefixModifiers = trimmed[..<range.lowerBound].split(separator: " ").map(String.init)
            guard prefixModifiers.allSatisfy({ modifiers.contains($0) || $0.hasPrefix("@") }) else { continue }
            if keyword == "init(" {
                return "init"
            }
            return String(trimmed[range.upperBound...].prefix { $0 != "(" && $0 != ":" && $0 != " " && $0 != "<" })
        }
        return nil
    }
}
