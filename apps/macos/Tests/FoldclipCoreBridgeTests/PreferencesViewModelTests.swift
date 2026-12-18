import AppKit
import CoreGraphics
import Darwin
import Foundation
import ImageIO
import SQLite3
import Testing
import UniformTypeIdentifiers
import FoldclipCoreBridge

private let sqliteTransient = unsafeBitCast(-1, to: sqlite3_destructor_type.self)

@MainActor
@Suite("PreferencesViewModel")
struct PreferencesViewModelTests {
    private struct Fixture {
        let root: URL
        let folderA: URL
        let folderB: URL
        let cache: URL
        let preferences: LocalPreferencesStore
        let defaults: UserDefaults
        let suiteName: String
    }

    private struct MaccyFixtureContent {
        let type: String
        let value: Data
    }

    private struct MaccyFixtureItem {
        let primaryKey: Int64
        let application: String?
        let firstCopiedAt: Double?
        let lastCopiedAt: Double?
        let pin: String?
        let title: String?
        let contents: [MaccyFixtureContent]
    }

    private enum MaccyFixtureError: Error {
        case sqlite(String)
    }

    private struct ClipyFixtureAsset {
        let type: String
        let value: Data
    }

    private struct ClipyFixtureHistory {
        let id: String
        let title: String
        let createdAt: Int64?
        let updateAt: Int64
        let deviceID: String?
        let assets: [ClipyFixtureAsset]
    }

    private struct ClipyFixtureSnippet {
        let id: String
        let title: String
        let content: String
        let index: Int
        let enabled: Bool
    }

    private struct ClipyFixtureFolder {
        let id: String
        let title: String
        let index: Int
        let enabled: Bool
        let snippets: [ClipyFixtureSnippet]
    }

    private enum ClipyFixtureError: Error {
        case sqlite(String)
    }

    private func makeFixture() throws -> Fixture {
        let root = try TestFixtures.makeTemporaryDirectory()
        let folderA = root.appendingPathComponent("sync-a", isDirectory: true)
        let folderB = root.appendingPathComponent("sync-b", isDirectory: true)
        let cache = root.appendingPathComponent("cache", isDirectory: true)
        let suite = TestFixtures.makeUserDefaults()
        let preferences = LocalPreferencesStore(defaults: suite.defaults)
        preferences.setCustomSyncFolderPath(folderA.path)
        return Fixture(root: root, folderA: folderA, folderB: folderB, cache: cache, preferences: preferences, defaults: suite.defaults, suiteName: suite.suiteName)
    }

    private func cleanUp(_ fixture: Fixture, _ store: FoldclipStore?) {
        store?.shutdown()
        UserDefaults(suiteName: fixture.suiteName)?.removePersistentDomain(forName: fixture.suiteName)
        try? FileManager.default.removeItem(at: fixture.root)
    }

    private func makeStore(_ fixture: Fixture) throws -> FoldclipStore {
        try FoldclipStore(preferencesStore: fixture.preferences, cacheDirectory: fixture.cache)
    }

    // MARK: - Shared config (config.toml via CoreEngine.update_config)

    @Test("Shared config fields enforce the core bounds: positive limits, 0 only for the two unlimited fields")
    func sharedConfigBoundaryValidation() throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        let model = PreferencesViewModel(store: store, preferences: fixture.preferences)
        model.load()

        // Every limit refuses 0 except history.max_items and history.max_age_days.
        model.updateField(.defaultVisibleHistory, "0")
        model.updateField(.foldGroupSize, "0")
        model.updateField(.maxImageSizeMb, "0")
        model.updateField(.maxTextSizeMb, "0")
        model.updateField(.maxItems, "0")
        model.updateField(.maxAgeDays, "0")
        #expect(model.issue(for: .defaultVisibleHistory) == .mustBePositive)
        #expect(model.issue(for: .foldGroupSize) == .mustBePositive)
        #expect(model.issue(for: .maxImageSizeMb) == .mustBePositive)
        #expect(model.issue(for: .maxTextSizeMb) == .mustBePositive)
        #expect(model.issue(for: .maxItems) == nil)
        #expect(model.issue(for: .maxAgeDays) == nil)

        // Non-integers, negatives and the upper bound.
        model.updateField(.defaultVisibleHistory, "abc")
        #expect(model.issue(for: .defaultVisibleHistory) == .notAnInteger)
        model.updateField(.defaultVisibleHistory, "-3")
        #expect(model.issue(for: .defaultVisibleHistory) == .notAnInteger)
        model.updateField(.defaultVisibleHistory, " 12 ")
        #expect(model.issue(for: .defaultVisibleHistory) == nil)
        model.updateField(.defaultVisibleHistory, "100001")
        #expect(model.issue(for: .defaultVisibleHistory) == .tooLarge)
        model.updateField(.defaultVisibleHistory, "100000")
        #expect(model.issue(for: .defaultVisibleHistory) == nil)
        model.updateField(.maxItems, "4294967296")
        #expect(model.issue(for: .maxItems) == .notAnInteger)
        model.updateField(.maxAgeDays, "36501")
        #expect(model.issue(for: .maxAgeDays) == .tooLarge)
        model.updateField(.maxImageSizeMb, "1024")
        #expect(model.issue(for: .maxImageSizeMb) == nil)
        model.updateField(.maxImageSizeMb, "1025")
        #expect(model.issue(for: .maxImageSizeMb) == .tooLarge)
    }

    @Test("Applying an invalid form throws and leaves config.toml untouched; a valid apply persists through the core")
    func applySharedConfig() throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        let model = PreferencesViewModel(store: store, preferences: fixture.preferences)
        model.load()
        let configURL = try #require(store.syncFolderURL?.appendingPathComponent("config.toml"))
        let before = try? Data(contentsOf: configURL)

        model.updateField(.defaultVisibleHistory, "0")
        #expect(model.isConfigDirty)
        #expect(throws: SharedConfigFormError.self) {
            try model.applySharedConfig()
        }
        #expect((try? Data(contentsOf: configURL)) == before)
        let unchanged = try store.config().config
        #expect(model.appliedConfig == unchanged)
        #expect(model.statusMessage == nil)

        #expect(model.configForm.moveToTopOnPaste == unchanged.history.moveToTopOnPaste)
        if unchanged.history.moveToTopOnPaste {
            model.configForm.moveToTopOnPaste = false
            #expect(model.isConfigDirty)
            model.revertSharedConfig()
            #expect(model.configForm.moveToTopOnPaste)
            #expect(!model.isConfigDirty)
        }

        model.updateField(.defaultVisibleHistory, "7")
        model.updateField(.foldGroupSize, "5")
        model.updateField(.maxItems, "250")
        model.updateField(.maxAgeDays, "14")
        model.updateField(.maxImageSizeMb, "8")
        model.updateField(.maxTextSizeMb, "2")
        #expect(model.isConfigDirty)
        #expect(model.issue(for: .defaultVisibleHistory) == nil)
        try model.applySharedConfig()

        let snapshot = try store.config()
        #expect(snapshot.config.display.defaultVisibleHistory == 7)
        #expect(snapshot.config.display.foldGroupSize == 5)
        #expect(snapshot.config.history.maxItems == 250)
        #expect(snapshot.config.history.maxAgeDays == 14)
        #expect(snapshot.config.history.maxImageSizeMb == 8)
        #expect(snapshot.config.history.maxTextSizeMb == 2)
        #expect(snapshot.config.history.moveToTopOnPaste == model.configForm.moveToTopOnPaste)
        #expect(FileManager.default.fileExists(atPath: configURL.path))
        #expect(model.appliedConfig == snapshot.config)
        #expect(model.configForm == SharedConfigForm(config: snapshot.config))
        #expect(!model.isConfigDirty)
        #expect(model.configWarnings == snapshot.warnings)
        #expect(model.statusMessage != nil)
        // The same values survive a fresh load (read back from config.toml).
        let reloaded = PreferencesViewModel(store: store, preferences: fixture.preferences)
        reloaded.load()
        #expect(reloaded.configForm[.maxItems] == "250")
        #expect(reloaded.configForm[.maxAgeDays] == "14")
        #expect(reloaded.configForm.moveToTopOnPaste == model.configForm.moveToTopOnPaste)

        // Revert restores the applied values.
        model.updateField(.maxItems, "999")
        #expect(model.isConfigDirty)
        model.revertSharedConfig()
        #expect(!model.isConfigDirty)
        #expect(model.configForm[.maxItems] == "250")
    }

    @Test("The shared paste-to-top switch is editable, dirty-tracked, applied and reloaded through config.toml")
    func applyMoveToTopOnPaste() throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        let model = PreferencesViewModel(store: store, preferences: fixture.preferences)
        model.load()
        #expect(model.configForm.moveToTopOnPaste)

        model.configForm.moveToTopOnPaste = false
        #expect(model.isConfigDirty)
        try model.applySharedConfig()
        #expect(!model.isConfigDirty)
        #expect(try store.config().config.history.moveToTopOnPaste == false)

        let reloaded = PreferencesViewModel(store: store, preferences: fixture.preferences)
        reloaded.load()
        #expect(reloaded.configForm.moveToTopOnPaste == false)

        reloaded.configForm.moveToTopOnPaste = true
        #expect(reloaded.isConfigDirty)
        reloaded.revertSharedConfig()
        #expect(reloaded.configForm.moveToTopOnPaste == false)
        #expect(!reloaded.isConfigDirty)
    }

    @Test("0 stays valid for unlimited history limits and round-trips through update_config")
    func unlimitedHistoryLimits() throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        let model = PreferencesViewModel(store: store, preferences: fixture.preferences)
        model.load()
        model.updateField(.maxItems, "0")
        model.updateField(.maxAgeDays, "0")
        try model.applySharedConfig()
        let snapshot = try store.config()
        #expect(snapshot.config.history.maxItems == 0)
        #expect(snapshot.config.history.maxAgeDays == 0)
    }

    // MARK: - Shortcuts

    @Test("Recording a combination another group uses is refused and leaves bindings untouched")
    func shortcutConflictDetection() throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        var notified = 0
        let model = PreferencesViewModel(store: store, preferences: fixture.preferences, notifyShortcutsChanged: { notified += 1 })

        let defaultHistory = HotkeyShortcut.openHistoryDefault
        #expect(model.shortcut(for: .openHistory) == defaultHistory)
        #expect(model.shortcutConflicting(with: defaultHistory, for: .openSnippets) == .openHistory)
        #expect(model.shortcutConflicting(with: defaultHistory, for: .openHistory) == nil)

        #expect(throws: ShortcutConflict.self) {
            try model.assignShortcut(defaultHistory, to: .openSnippets)
        }
        #expect(model.shortcutConflict?.action == .openSnippets)
        #expect(model.shortcutConflict?.other == .openHistory)
        #expect(model.shortcutConflict?.shortcut == defaultHistory)
        #expect(model.shortcutConflict?.localizedDescription == "「\(HotkeyAction.openHistory.title)」已占用 \(defaultHistory.displayString)。")
        #expect(model.shortcut(for: .openSnippets) == HotkeyShortcut.openSnippetsDefault)
        #expect(fixture.preferences.preferences.hotkeys == HotkeyBindings())
        #expect(notified == 0)
    }

    @Test("The conflict banner is dropped on demand and when the window reloads; the next collision shows it again")
    func shortcutConflictClears() throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        let model = PreferencesViewModel(store: store, preferences: fixture.preferences)
        let conflict = HotkeyShortcut.openHistoryDefault

        #expect(throws: ShortcutConflict.self) { try model.assignShortcut(conflict, to: .openSnippets) }
        #expect(model.shortcutConflict != nil)
        model.clearShortcutConflict()
        #expect(model.shortcutConflict == nil)

        #expect(throws: ShortcutConflict.self) { try model.assignShortcut(conflict, to: .openSnippets) }
        #expect(model.shortcutConflict != nil)
        model.load()
        #expect(model.shortcutConflict == nil)
    }

    @Test("load() re-reads the store so Sync & Storage stats are current before any event arrives")
    func loadRefreshesStoreStats() throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        let group = try store.createSnippetGroup(CreateSnippetGroupRequest(name: "Work", order: nil, enabled: true))
        _ = try store.createSnippet(CreateSnippetRequest(groupId: group.id, title: "Deploy", body: "npm run deploy", order: nil, enabled: true))
        // No await: the SnippetsChanged event has not been delivered yet.
        #expect(store.stats?.snippetCount == 0)

        let model = PreferencesViewModel(store: store, preferences: fixture.preferences)
        model.load()

        #expect(model.stats?.snippetCount == 1)
        #expect(model.stats?.snippetGroupCount == 1)
    }

    @Test("Assigning, clearing and restoring shortcuts persist to UserDefaults and notify the hotkey manager")
    func shortcutEditingNotifies() throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        var notified = 0
        let model = PreferencesViewModel(store: store, preferences: fixture.preferences, notifyShortcutsChanged: { notified += 1 })

        let custom = HotkeyShortcut(keyCode: 0x23, modifiers: [.command, .option])
        try model.assignShortcut(custom, to: .openSnippets)
        #expect(model.shortcut(for: .openSnippets) == custom)
        #expect(fixture.preferences.preferences.hotkeys.openSnippets == custom)
        #expect(model.shortcutConflict == nil)
        #expect(notified == 1)

        // A fresh store instance sees the persisted binding.
        let reloaded = LocalPreferencesStore(defaults: fixture.defaults)
        #expect(reloaded.preferences.hotkeys.openSnippets == custom)

        model.clearShortcut(for: .openSnippets)
        #expect(model.shortcut(for: .openSnippets) == nil)
        #expect(fixture.preferences.preferences.hotkeys.openSnippets == nil)
        #expect(notified == 2)

        // Re-assigning a combination to openSnippets notifies and keeps no conflict.
        try model.assignShortcut(custom, to: .openSnippets)
        try model.assignShortcut(custom, to: .openSnippets)
        #expect(notified == 4)

        model.restoreDefaultShortcuts()
        #expect(fixture.preferences.preferences.hotkeys == HotkeyBindings())
        #expect(model.shortcut(for: .openSnippets) == HotkeyBindings().openSnippets)
        #expect(notified == 5)
    }

    @Test("Sequential Paste has its own shortcut slot: unbound by default, clears when cleared, restores to nil")
    func sequentialPasteShortcutEditing() throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        var notified = 0
        let model = PreferencesViewModel(store: store, preferences: fixture.preferences, notifyShortcutsChanged: { notified += 1 })
        #expect(model.shortcut(for: .sequentialPaste) == nil)

        let custom = HotkeyShortcut(keyCode: 0x23, modifiers: [.command, .option, .shift])
        try model.assignShortcut(custom, to: .sequentialPaste)
        #expect(model.shortcut(for: .sequentialPaste) == custom)
        #expect(fixture.preferences.preferences.hotkeys.sequentialPaste == custom)
        #expect(model.shortcut(for: .openHistory) == HotkeyBindings().openHistory)
        #expect(notified == 1)

        model.clearShortcut(for: .sequentialPaste)
        #expect(model.shortcut(for: .sequentialPaste) == nil)
        #expect(fixture.preferences.preferences.hotkeys.sequentialPaste == nil)
        #expect(notified == 2)

        try model.assignShortcut(custom, to: .sequentialPaste)
        model.restoreDefaultShortcuts()
        #expect(fixture.preferences.preferences.hotkeys == HotkeyBindings())
        #expect(model.shortcut(for: .sequentialPaste) == nil)
    }

    @Test("Recorder events: modifiers-only keys are ignored, Esc cancels, a valid combination is captured")
    func recorderOutcomes() throws {
        func event(keyCode: UInt16, flags: NSEvent.ModifierFlags, characters: String = "v") throws -> NSEvent {
            try #require(NSEvent.keyEvent(
                with: .keyDown,
                location: .zero,
                modifierFlags: flags,
                timestamp: 0,
                windowNumber: 0,
                context: nil,
                characters: characters,
                charactersIgnoringModifiers: characters,
                isARepeat: false,
                keyCode: keyCode
            ))
        }

        #expect(ShortcutRecorderMonitor.outcome(for: try event(keyCode: 53, flags: [])) == .cancelled)
        #expect(ShortcutRecorderMonitor.outcome(for: try event(keyCode: 53, flags: [.command])) == .captured(HotkeyShortcut(keyCode: 53, modifiers: [.command])))
        #expect(ShortcutRecorderMonitor.outcome(for: try event(keyCode: 0x09, flags: [])) == nil)
        #expect(ShortcutRecorderMonitor.outcome(for: try event(keyCode: 0x09, flags: [.shift])) == nil)
        #expect(ShortcutRecorderMonitor.outcome(for: try event(keyCode: 0x09, flags: [.command, .shift])) == .captured(HotkeyShortcut.openHistoryDefault))
        #expect(ShortcutRecorderMonitor.outcome(for: try event(keyCode: 0x0B, flags: [.command, .shift])) == .captured(HotkeyShortcut.openSnippetsDefault))

        let monitor = ShortcutRecorderMonitor()
        #expect(!monitor.isActive)
        monitor.start(onCapture: { _ in }, onCancel: {})
        #expect(monitor.isActive)
        monitor.stop()
        #expect(!monitor.isActive)

        // Switching directly between rows must not let the old row's delayed stop() tear down the new row's listener.
        monitor.start(owner: HotkeyAction.openHistory, onCapture: { _ in }, onCancel: {})
        #expect(monitor.isActive)
        monitor.start(owner: HotkeyAction.openSnippets, onCapture: { _ in }, onCancel: {})
        #expect(monitor.isActive)
        monitor.stop(owner: HotkeyAction.openHistory)
        #expect(monitor.isActive)
        monitor.stop(owner: HotkeyAction.openSnippets)
        #expect(!monitor.isActive)
    }

    @Test("Shortcut recording pauses global hotkeys, switches rows safely, and keeps conflicts local")
    func shortcutRecordingPausesHotKeysAndKeepsConflictsLocal() throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        var pauseTransitions: [Bool] = []
        let model = PreferencesViewModel(
            store: store,
            preferences: fixture.preferences,
            setHotKeysPaused: { pauseTransitions.append($0) }
        )

        model.recordingAction = .openHistory
        #expect(pauseTransitions == [true])
        model.recordingAction = .openSnippets
        #expect(pauseTransitions == [true])

        // Colliding with openHistory's shortcut keeps conflict local and does not pollute lastError.
        model.commitRecordedShortcut(.openHistoryDefault, for: .openSnippets)
        #expect(model.recordingAction == nil)
        #expect(pauseTransitions == [true, false])
        #expect(model.shortcutConflict?.action == .openSnippets)
        #expect(model.shortcutConflict?.other == .openHistory)
        #expect(model.lastError == nil)
    }

    // MARK: - Privacy

    @Test("Blocked bundle identifiers are trimmed, deduplicated and removable")
    func blockedIdentifiersAddRemoveDedupe() throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        let model = PreferencesViewModel(store: store, preferences: fixture.preferences)
        let builtIns = LocalPreferences.builtInBlockedBundleIdentifiers

        #expect(model.addBlockedBundleIdentifier("com.example.alpha"))
        #expect(!model.addBlockedBundleIdentifier("com.example.alpha"))
        #expect(!model.addBlockedBundleIdentifier("   "))
        #expect(!model.addBlockedBundleIdentifier("\n"))
        #expect(model.addBlockedBundleIdentifier("  com.example.beta  "))
        #expect(model.blockedBundleIdentifiers == builtIns + ["com.example.alpha", "com.example.beta"])
        #expect(fixture.preferences.isBlocked(bundleIdentifier: "com.example.alpha"))
        #expect(fixture.preferences.preferences.blockedBundleIdentifiers == builtIns + ["com.example.alpha", "com.example.beta"])

        model.removeBlockedBundleIdentifier("com.example.alpha")
        #expect(model.blockedBundleIdentifiers == builtIns + ["com.example.beta"])
        #expect(!fixture.preferences.isBlocked(bundleIdentifier: "com.example.alpha"))
        model.removeBlockedBundleIdentifier("com.example.missing")
        #expect(model.blockedBundleIdentifiers == builtIns + ["com.example.beta"])
    }

    @Test("Applications picked from NSOpenPanel are blocked by bundle identifier, skipping non-bundles and duplicates")
    func blockedApplicationsFromBundleURLs() throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        let model = PreferencesViewModel(store: store, preferences: fixture.preferences)

        func makeBundle(named name: String, identifier: String) throws -> URL {
            let url = fixture.root.appendingPathComponent("\(name).app", isDirectory: true)
            let contents = url.appendingPathComponent("Contents", isDirectory: true)
            try FileManager.default.createDirectory(at: contents, withIntermediateDirectories: true)
            let plist = """
            <?xml version="1.0" encoding="UTF-8"?>
            <!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
            <plist version="1.0"><dict>
            <key>CFBundleIdentifier</key><string>\(identifier)</string>
            <key>CFBundleName</key><string>\(name)</string>
            <key>CFBundleExecutable</key><string>\(name)</string>
            <key>CFBundlePackageType</key><string>APPL</string>
            </dict></plist>
            """
            try Data(plist.utf8).write(to: contents.appendingPathComponent("Info.plist"))
            return url
        }

        let first = try makeBundle(named: "Alpha", identifier: "com.example.panel.alpha")
        let duplicate = try makeBundle(named: "AlphaCopy", identifier: "com.example.panel.alpha")
        let second = try makeBundle(named: "Beta", identifier: "com.example.panel.beta")
        let plainFile = fixture.root.appendingPathComponent("notes.txt")
        try Data("not an app".utf8).write(to: plainFile)

        let builtIns = LocalPreferences.builtInBlockedBundleIdentifiers
        let added = model.addBlockedApplications(at: [first, duplicate, second, plainFile])
        #expect(added == ["com.example.panel.alpha", "com.example.panel.beta"])
        #expect(model.blockedBundleIdentifiers == builtIns + ["com.example.panel.alpha", "com.example.panel.beta"])
        #expect(model.addBlockedApplications(at: [first, second]).isEmpty)
    }

    // MARK: - Sync Folder

    @Test("Switching the Sync Folder keeps the old folder untouched, reconciles the new one and explains how to merge")
    func switchSyncFolderKeepsOldFolderAndReconcilesNew() throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        let model = PreferencesViewModel(store: store, preferences: fixture.preferences)
        model.load()

        try store.writeText("alpha")
        let filesInOldFolder = try TestFixtures.relativeFiles(in: fixture.folderA)
        #expect(!filesInOldFolder.isEmpty)

        // A clip that arrived in the new folder before it was selected must be indexed by the
        // Reconcile that runs when the folder is opened.
        let external = fixture.folderB.appendingPathComponent("history/2026-01-02/030405000_deadbeef.txt")
        try FileManager.default.createDirectory(at: external.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data("already in the new folder".utf8).write(to: external)

        model.switchSyncFolder(to: fixture.folderB)
        #expect(model.lastError == nil)
        #expect(store.syncFolderPath == fixture.folderB.path)
        #expect(model.syncFolderPath == fixture.folderB.path)
        #expect(fixture.preferences.preferences.customSyncFolderPath == fixture.folderB.path)
        #expect(store.overview?.visibleHistory.map(\.relativePath) == ["history/2026-01-02/030405000_deadbeef.txt"])
        #expect(try store.search("already").clips.count == 1)

        // The old folder still holds every file it had (nothing deleted or moved).
        #expect(try TestFixtures.relativeFiles(in: fixture.folderA) == filesInOldFolder)
        #expect(try store.search("alpha").clips.isEmpty)

        // The notice names both folders and tells the user to merge by hand.
        let notice = try #require(model.syncFolderNotice)
        #expect(notice.contains(fixture.folderB.path))
        #expect(notice.contains(fixture.folderA.path))
        #expect(notice.contains("保持原样未动"))
        #expect(notice.contains("手动复制"))
        #expect(PreferencesViewModel.syncFolderSwitchedNotice(to: fixture.folderB.path, previous: fixture.folderA.path) == notice)

        // Storage figures are refreshed for the new folder.
        #expect(model.cacheDirectoryPath == fixture.cache.path)
    }

    @Test("Rescan, cache rebuild, storage stats and ignore-template copy work from the Sync & Storage tab")
    func syncAndStorageActions() async throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        var copied: [String] = []
        let model = PreferencesViewModel(
            store: store,
            preferences: fixture.preferences,
            copyToPasteboard: { copied.append($0) }
        )
        model.load()

        model.refreshStorage()
        #expect(model.localCacheBytes > 0)
        #expect(model.stats?.historyCount == 0)

        let external = fixture.folderA.appendingPathComponent("history/2099-01-03/040506000_cafebabe.txt")
        try FileManager.default.createDirectory(at: external.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data("reconciled clip".utf8).write(to: external)
        model.rescanSyncFolder()
        #expect(model.lastError == nil)
        #expect(model.statusMessage != nil)
        for _ in 0..<200 where (model.stats?.historyCount ?? 0) == 0 {
            try await Task.sleep(for: .milliseconds(10))
        }
        #expect(model.stats?.historyCount == 1)
        #expect(try store.search("reconciled").clips.count == 1)

        try model.rebuildLocalCache()
        #expect(model.lastError == nil)
        #expect(model.stats?.historyCount == 1)
        #expect(FileManager.default.fileExists(atPath: fixture.cache.appendingPathComponent("index.db").path))
        #expect(model.localCacheBytes > 0)

        model.copyGitignoreTemplate()
        model.copyStignoreTemplate()
        #expect(copied == [SyncIgnoreTemplates.gitignore, SyncIgnoreTemplates.stignore])
        #expect(SyncIgnoreTemplates.gitignore.contains(".foldclip-tmp-*"))
        #expect(SyncIgnoreTemplates.stignore.contains(".stfolder/"))
    }

    @Test("Template copy marks pasteboard writes internal so PasteboardMonitor ignores them")
    func templateCopyMarkedInternalAndIgnoredByMonitor() throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }

        let clipboard = RecordingClipboardWriter()
        let selfWrites = SelfWriteRegistry()
        var recordedText: String?
        let model = PreferencesViewModel(
            store: store,
            preferences: fixture.preferences,
            copyToPasteboard: { text in
                let changeCount = clipboard.write(text: text, markingInternal: true)
                selfWrites.register(changeCount: changeCount)
                recordedText = text
            }
        )

        model.copyGitignoreTemplate()
        #expect(recordedText == SyncIgnoreTemplates.gitignore)
        #expect(clipboard.markingFlags == [true])

        let snapshot = StubPasteboardSnapshot(
            changeCount: 1,
            typeIdentifiers: [PasteboardTypeIdentifier.internalMarker, PasteboardTypeIdentifier.plainText],
            strings: [PasteboardTypeIdentifier.plainText: SyncIgnoreTemplates.gitignore]
        )
        let provider = StubSnapshotProvider(snapshot)
        var captured: [PasteboardCapture] = []
        let monitor = PasteboardMonitor(
            snapshotProvider: provider,
            applicationProvider: StubApplicationProvider(),
            filter: PasteboardFilter(selfWrites: selfWrites),
            preferences: { fixture.preferences.preferences },
            deviceName: { "Test Mac" },
            onCapture: { captured.append($0) }
        )

        #expect(monitor.pollOnce() == .ignored(.internalWrite))
        #expect(captured.isEmpty)
    }

    @Test("Re-opening PreferencesWindowController reloads external config.toml edits")
    func preferencesWindowShowReloadsExternalConfig() throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }

        let controller = PreferencesWindowController(
            store: store,
            preferences: fixture.preferences,
            notifyShortcutsChanged: {}
        )
        controller.show()
        #expect(controller.model.appliedConfig?.history.maxItems == 10_000)
        controller.close()

        var updated = try store.config().config
        updated.history.maxItems = 123
        _ = try store.updateConfig(updated)

        controller.show()
        #expect(controller.model.appliedConfig?.history.maxItems == 123)
        #expect(controller.model.configForm[.maxItems] == "123")
        controller.close()
    }

    @Test("Async import preparation surfaces progress and rejects concurrent actions")
    func asyncImportPrepareSurfacesProgressAndBlocksConcurrency() async throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }

        let databaseURL = fixture.root.appendingPathComponent("async-prep/Storage.sqlite")
        let items = (0..<12).map { idx in
            MaccyFixtureItem(
                primaryKey: Int64(idx + 1),
                application: "com.apple.Notes",
                firstCopiedAt: Double(idx),
                lastCopiedAt: Double(idx),
                pin: nil,
                title: "item-\(idx)",
                contents: [MaccyFixtureContent(type: "public.utf8-plain-text", value: Data("body-\(idx)".utf8))]
            )
        }
        try makeMaccyDatabase(at: databaseURL, items: items, orphanContents: [], danglingContents: [])

        let model = PreferencesViewModel(store: store, preferences: fixture.preferences)
        model.load()

        let task = Task { @MainActor in
            try await model.prepareMaccyImport(from: databaseURL)
        }
        await Task.yield()
        #expect(model.isPreparingImport || model.pendingMaccyImport != nil)
        if model.isPreparingImport {
            #expect(model.isImportBusy)
            #expect(model.importProgressMessage != nil)
            await #expect(throws: PreferencesActionError.importInProgress) {
                try await model.prepareMaccyImport(from: databaseURL)
            }
        }
        let preview = try await task.value
        #expect(preview.totalEntries == 12)
        #expect(!model.isPreparingImport)
        #expect(!model.isImportBusy)
        #expect(model.importProgressMessage == nil)
    }

    @Test("Default location drops the custom path and themes persist to UserDefaults")
    func defaultLocationAndTheme() throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        let model = PreferencesViewModel(store: store, preferences: fixture.preferences)

        model.setTheme(.dark)
        #expect(fixture.preferences.preferences.theme == .dark)
        model.setTheme(.system)
        #expect(fixture.preferences.preferences.theme == .system)

        model.useDefaultSyncFolder()
        #expect(fixture.preferences.preferences.customSyncFolderPath == nil)
        #expect(store.syncFolderPath != fixture.folderA.path)
        let notice = try #require(model.syncFolderNotice)
        #expect(notice.contains(fixture.folderA.path))
        #expect(notice.contains("保持原样未动"))
    }

    @Test("Panel position mode exposes localized titles and persists device-locally without touching Sync Folder")
    func panelPositionModeSelection() throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        let model = PreferencesViewModel(store: store, preferences: fixture.preferences)

        #expect(PanelPositionMode.allCases == [.followCursor, .screenCenter, .belowMenuBar, .rememberLastPosition])
        #expect(PanelPositionMode.allCases.map(\.title) == ["跟随光标", "屏幕居中", "菜单栏下方", "记住上次位置"])
        #expect(model.panelPositionMode == .followCursor)

        let syncFilesBefore = try TestFixtures.relativeFiles(in: fixture.folderA)
        model.setPanelPositionMode(.rememberLastPosition)

        #expect(model.panelPositionMode == .rememberLastPosition)
        #expect(fixture.preferences.preferences.panelPositionMode == .rememberLastPosition)
        #expect(LocalPreferencesStore(defaults: fixture.defaults).preferences.panelPositionMode == .rememberLastPosition)
        #expect(try TestFixtures.relativeFiles(in: fixture.folderA) == syncFilesBefore)
    }

    // MARK: - Redesign metadata & on-demand privacy app resolution

    @Test("PreferencesTab exposes SF Symbols and SharedConfigField exposes compact unit labels")
    func tabIconsAndConfigUnits() {
        #expect(PreferencesTab.general.systemImage == "gearshape")
        #expect(PreferencesTab.history.systemImage == "clock")
        #expect(PreferencesTab.shortcuts.systemImage == "keyboard")
        #expect(PreferencesTab.privacy.systemImage == "hand.raised")
        #expect(PreferencesTab.sync.systemImage == "externaldrive")
        for tab in PreferencesTab.allCases {
            #expect(!tab.systemImage.isEmpty)
        }

        #expect(SharedConfigField.defaultVisibleHistory.unitLabel == "条")
        #expect(SharedConfigField.foldGroupSize.unitLabel == "条")
        #expect(SharedConfigField.maxItems.unitLabel == "条")
        #expect(SharedConfigField.maxAgeDays.unitLabel == "天")
        #expect(SharedConfigField.maxImageSizeMb.unitLabel == "MB")
        #expect(SharedConfigField.maxTextSizeMb.unitLabel == "MB")
    }

    @Test("Privacy tab resolves blocked app info strictly on demand and clears cached icons on disappear")
    func privacyAppResolutionOnDemand() throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }

        var queriedIdentifiers: [String] = []
        let stubIcon = NSImage(size: NSSize(width: 18, height: 18))
        let model = PreferencesViewModel(
            store: store,
            preferences: fixture.preferences,
            resolveApplication: { identifier in
                queriedIdentifiers.append(identifier)
                if identifier == "com.1password.1password" {
                    return ResolvedApplicationInfo(bundleIdentifier: identifier, displayName: "1Password", icon: stubIcon)
                }
                if identifier == "com.example.live" {
                    return ResolvedApplicationInfo(bundleIdentifier: identifier, displayName: "Live App", icon: stubIcon)
                }
                return ResolvedApplicationInfo(bundleIdentifier: identifier, displayName: nil, icon: nil)
            }
        )

        // Initializing and calling load() must not resolve icons eagerly before Privacy opens.
        #expect(model.resolvedBlockedApplications.isEmpty)
        #expect(queriedIdentifiers.isEmpty)
        model.load()
        #expect(model.resolvedBlockedApplications.isEmpty)
        #expect(queriedIdentifiers.isEmpty)

        // Opening Privacy resolves current blocked identifiers on demand.
        model.resolveBlockedApplications()
        #expect(queriedIdentifiers.count == model.blockedBundleIdentifiers.count)
        #expect(model.resolvedBlockedApplications["com.1password.1password"]?.displayName == "1Password")
        #expect(model.resolvedBlockedApplications["com.1password.1password"]?.icon === stubIcon)
        let bitwarden = try #require(model.resolvedBlockedApplications["com.bitwarden.desktop"])
        #expect(bitwarden.displayName == nil)
        #expect(bitwarden.icon == nil)

        // Adding while Privacy is active resolves the new entry; removing drops it immediately.
        #expect(model.addBlockedBundleIdentifier("com.example.live"))
        #expect(model.resolvedBlockedApplications["com.example.live"]?.displayName == "Live App")
        model.removeBlockedBundleIdentifier("com.example.live")
        #expect(model.resolvedBlockedApplications["com.example.live"] == nil)

        // Leaving Privacy clears all cached resolved info/bitmaps; adding afterwards stays lazy.
        model.clearResolvedBlockedApplications()
        #expect(model.resolvedBlockedApplications.isEmpty)
        let countBeforeInactiveAdd = queriedIdentifiers.count
        #expect(model.addBlockedBundleIdentifier("com.example.inactive"))
        #expect(queriedIdentifiers.count == countBeforeInactiveAdd)
        #expect(model.resolvedBlockedApplications.isEmpty)
    }

    @Test("Workspace app resolver rasterizes a 18x18pt bitmap and windowWillClose releases Privacy cache")
    func workspaceResolverAndWindowCloseCleanup() throws {
        let missing = PreferencesViewModel.resolveWorkspaceApplication(bundleIdentifier: "com.foldclip.nonexistent.\(UUID().uuidString)")
        #expect(missing.displayName == nil)
        #expect(missing.icon == nil)

        // Finder exists on every macOS host and produces a rasterized 18×18pt NSBitmapImageRep.
        let finder = PreferencesViewModel.resolveWorkspaceApplication(bundleIdentifier: "com.apple.finder")
        let icon = try #require(finder.icon)
        #expect(icon.size == NSSize(width: 18, height: 18))
        #expect(icon.representations.count == 1)
        #expect(icon.representations.first is NSBitmapImageRep)

        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }

        let controller = PreferencesWindowController(
            store: store,
            preferences: fixture.preferences,
            notifyShortcutsChanged: {}
        )
        #expect(controller.window?.title == "Foldclip 设置")
        controller.model.resolveBlockedApplications()
        #expect(!controller.model.resolvedBlockedApplications.isEmpty)

        controller.windowWillClose(Notification(name: NSWindow.willCloseNotification, object: controller.window))
        #expect(controller.model.resolvedBlockedApplications.isEmpty)
        #expect(controller.model.recordingAction == nil)
    }

    // MARK: - External Import (Clipy snippets.xml)

    @Test("Importing Clipy snippets.xml preserves whitespace, merges groups, deduplicates, and suffixes title collisions")
    func importClipySnippetsXMLEndToEnd() throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        let model = PreferencesViewModel(store: store, preferences: fixture.preferences)
        model.load()

        let xmlURL1 = fixture.root.appendingPathComponent("snippets-1.xml")
        let xml1 = """
        <?xml version="1.0" encoding="UTF-8"?>
        <folders>
          <folder>
            <title>工作</title>
            <snippets>
              <snippet>
                <title>签名</title>
                <content>  第一行
        \t第二行
          </content>
              </snippet>
              <snippet>
                <title>问候</title>
                <content>你好！</content>
              </snippet>
            </snippets>
          </folder>
        </folders>
        """
        try Data(xml1.utf8).write(to: xmlURL1)

        let report1 = try model.importClipySnippetsXML(from: xmlURL1)
        #expect(report1.snippetGroupsCreated == 1)
        #expect(report1.snippetGroupsMerged == 0)
        #expect(report1.snippetsImported == 2)
        #expect(report1.snippetsDeduplicated == 0)
        #expect(model.importErrorMessage == nil)
        #expect(model.lastImportReport == report1)
        let summary1 = try #require(model.importSummaryMessage)
        #expect(summary1.contains("新建分组 1 个"))
        #expect(summary1.contains("新增片段 2 条"))
        #expect(model.statusMessage == nil)
        #expect(model.stats?.snippetGroupCount == 1)
        #expect(model.stats?.snippetCount == 2)
        #expect(store.snippets.contains { $0.summary.title == "签名" && $0.body == "  第一行\n\t第二行\n  " })

        let xmlURL2 = fixture.root.appendingPathComponent("snippets-2.xml")
        let xml2 = """
        <folders>
          <folder>
            <title>工作</title>
            <snippets>
              <snippet>
                <title>问候</title>
                <content>你好！</content>
              </snippet>
              <snippet>
                <title>签名</title>
                <content>新版本签名</content>
              </snippet>
            </snippets>
          </folder>
        </folders>
        """
        try Data(xml2.utf8).write(to: xmlURL2)

        let report2 = try model.importClipySnippetsXML(from: xmlURL2)
        #expect(report2.snippetGroupsCreated == 0)
        #expect(report2.snippetGroupsMerged == 1)
        #expect(report2.snippetsImported == 1)
        #expect(report2.snippetsDeduplicated == 1)
        #expect(model.stats?.snippetGroupCount == 1)
        #expect(model.stats?.snippetCount == 3)
        #expect(store.snippets.contains { $0.summary.title == "签名 (2)" && $0.body == "新版本签名" })

        // Switching Sync Folder clears import feedback from the previous folder.
        model.switchSyncFolder(to: fixture.folderB)
        #expect(model.importSummaryMessage == nil)
        #expect(model.importErrorMessage == nil)
        #expect(model.lastImportReport == nil)
    }

    @Test("Importing malformed or missing Clipy snippets.xml surfaces error feedback and leaves state intact")
    func importClipySnippetsXMLErrorFeedback() throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        let model = PreferencesViewModel(store: store, preferences: fixture.preferences)
        model.load()

        let malformedURL = fixture.root.appendingPathComponent("broken.xml")
        try Data("<plist><dict/></plist>".utf8).write(to: malformedURL)

        #expect(throws: Error.self) {
            try model.importClipySnippetsXML(from: malformedURL)
        }
        #expect(model.importErrorMessage != nil)
        #expect(model.importSummaryMessage == nil)
        #expect(model.stats?.snippetCount == 0)

        let missingURL = fixture.root.appendingPathComponent("missing.xml")
        #expect(throws: Error.self) {
            try model.importClipySnippetsXML(from: missingURL)
        }
        #expect(model.importErrorMessage != nil)
    }

    // MARK: - External Import (Clipy sqlite.db)

    @Test("Clipy default paths target Application Support sqlite.db and legacy default.realm")
    func clipyDefaultDatabasePaths() {
        let home = FileManager.default.homeDirectoryForCurrentUser
        #expect(PreferencesViewModel.defaultClipyDatabaseURLs.map(\.path) == [
            home.appendingPathComponent(
                "Library/Application Support/com.clipy-app.Clipy/sqlite.db"
            ).path,
        ])
        #expect(PreferencesViewModel.defaultClipyLegacyRealmURLs.map(\.path) == [
            home.appendingPathComponent(
                "Library/Application Support/Clipy/default.realm"
            ).path,
            home.appendingPathComponent(
                "Library/Application Support/com.clipy-app.Clipy/default.realm"
            ).path,
        ])
    }

    @Test("Clipy detection prioritizes sqlite.db, flags unreadable databases, and surfaces legacy default.realm guidance")
    func clipyDetectionAndLegacyRealmVisibility() async throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        let databaseURL = fixture.root.appendingPathComponent("clipy/sqlite.db")
        let realmURL = fixture.root.appendingPathComponent("clipy/default.realm")
        let model = PreferencesViewModel(
            store: store,
            preferences: fixture.preferences,
            clipyDatabaseCandidates: [databaseURL],
            clipyLegacyRealmCandidates: [realmURL]
        )
        model.load()
        #expect(!model.isClipyImportAvailable)
        #expect(!model.isClipyLegacyRealmDetected)
        #expect(model.clipyDatabaseURL == nil)
        #expect(model.clipyLegacyRealmURL == nil)
        await #expect(throws: ClipyImportError.databaseNotFound) {
            try await model.prepareClipyImport()
        }
        #expect(model.importErrorMessage != nil)
        #expect(model.pendingClipyImport == nil)

        try FileManager.default.createDirectory(
            at: realmURL.deletingLastPathComponent(),
            withIntermediateDirectories: true
        )
        try Data("legacy realm placeholder".utf8).write(to: realmURL)
        model.refreshStorage()
        #expect(!model.isClipyImportAvailable)
        #expect(model.isClipyLegacyRealmDetected)
        #expect(model.clipyLegacyRealmURL == realmURL)

        try makeClipyDatabase(at: databaseURL, histories: [], folders: [])
        model.refreshStorage()
        #expect(model.isClipyImportAvailable)
        #expect(model.clipyDatabaseURL == databaseURL)
        #expect(!model.clipyImportNeedsAuthorization)
        #expect(!model.isClipyLegacyRealmDetected)
        #expect(model.clipyLegacyRealmURL == nil)

        try FileManager.default.setAttributes(
            [.posixPermissions: 0o000],
            ofItemAtPath: databaseURL.path
        )
        defer {
            try? FileManager.default.setAttributes(
                [.posixPermissions: 0o644],
                ofItemAtPath: databaseURL.path
            )
        }
        model.refreshStorage()
        #expect(model.isClipyImportAvailable)
        #expect(model.clipyImportNeedsAuthorization)
        await #expect(throws: ClipyImportError.authorizationRequired) {
            try await model.prepareClipyImport()
        }
        #expect(model.importErrorMessage != nil)
        #expect(model.pendingClipyImport == nil)

        try FileManager.default.setAttributes(
            [.posixPermissions: 0o644],
            ofItemAtPath: databaseURL.path
        )
        try FileManager.default.removeItem(at: databaseURL)
        model.refreshStorage()
        #expect(!model.isClipyImportAvailable)
        #expect(model.isClipyLegacyRealmDetected)
        #expect(model.clipyLegacyRealmURL == realmURL)
    }

    @Test("Importing Clipy sqlite.db converts formats, preserves timestamps and device, filters unsupported, and merges snippets")
    func importClipyStorageEndToEnd() async throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        let databaseURL = fixture.root.appendingPathComponent("clipy/sqlite.db")
        let model = PreferencesViewModel(
            store: store,
            preferences: fixture.preferences,
            clipyDatabaseCandidates: [databaseURL]
        )
        model.load()

        let seedXML = fixture.root.appendingPathComponent("seed-clipy.xml")
        let seed = """
        <folders>
          <folder>
            <title>工作</title>
            <snippets>
              <snippet>
                <title>已有片段</title>
                <content>保留内容</content>
              </snippet>
            </snippets>
          </folder>
        </folders>
        """
        try Data(seed.utf8).write(to: seedXML)
        _ = try model.importClipySnippetsXML(from: seedXML)

        let baseMs = (Int64(Date().timeIntervalSince1970) - 3_600) * 1_000
        let baseSeconds = baseMs / 1_000
        let heic = try #require(makeHEICData())
        let histories: [ClipyFixtureHistory] = [
            ClipyFixtureHistory(
                id: "plain",
                title: "Clipy Custom Title",
                createdAt: baseSeconds,
                updateAt: baseSeconds + 50,
                deviceID: "MacBook-Pro",
                assets: [ClipyFixtureAsset(
                    type: "public.utf8-plain-text",
                    value: Data("Clipy plain history".utf8)
                )]
            ),
            ClipyFixtureHistory(
                id: "rtf",
                title: "RTF Custom Title",
                createdAt: nil,
                updateAt: baseSeconds + 1,
                deviceID: nil,
                assets: [ClipyFixtureAsset(
                    type: "public.rtf",
                    value: Data(#"{\rtf1\ansi\deff0 Clipy rich text}"#.utf8)
                )]
            ),
            ClipyFixtureHistory(
                id: "html",
                title: "HTML Custom Title",
                createdAt: baseSeconds + 2,
                updateAt: baseSeconds + 2,
                deviceID: " ",
                assets: [ClipyFixtureAsset(
                    type: "public.html",
                    value: Data("<html><body><p>Clipy <b>html</b> body</p></body></html>".utf8)
                )]
            ),
            ClipyFixtureHistory(
                id: "tiff",
                title: "TIFF Custom Title",
                createdAt: baseSeconds + 3,
                updateAt: baseSeconds + 3,
                deviceID: nil,
                assets: [ClipyFixtureAsset(type: "public.tiff", value: TestFixtures.tiffData())]
            ),
            ClipyFixtureHistory(
                id: "heic",
                title: "HEIC Custom Title",
                createdAt: baseSeconds + 4,
                updateAt: baseSeconds + 4,
                deviceID: nil,
                assets: [ClipyFixtureAsset(type: "public.heic", value: heic)]
            ),
            ClipyFixtureHistory(
                id: "png",
                title: "PNG Custom Title",
                createdAt: baseSeconds + 5,
                updateAt: baseSeconds + 5,
                deviceID: nil,
                assets: [ClipyFixtureAsset(type: "public.png", value: TestFixtures.pngData())]
            ),
            ClipyFixtureHistory(
                id: "legacy-text",
                title: "Legacy Custom Title",
                createdAt: baseSeconds + 6,
                updateAt: baseSeconds + 6,
                deviceID: nil,
                assets: [ClipyFixtureAsset(
                    type: "NSStringPboardType",
                    value: Data("Legacy Clipy text".utf8)
                )]
            ),
            ClipyFixtureHistory(
                id: "pdf",
                title: "PDF Custom Title",
                createdAt: baseSeconds + 7,
                updateAt: baseSeconds + 7,
                deviceID: nil,
                assets: [ClipyFixtureAsset(type: "com.adobe.pdf", value: Data("%PDF-1.4\n".utf8))]
            ),
            ClipyFixtureHistory(
                id: "file-url",
                title: "File Custom Title",
                createdAt: baseSeconds + 8,
                updateAt: baseSeconds + 8,
                deviceID: nil,
                assets: [ClipyFixtureAsset(
                    type: "public.file-url",
                    value: Data("file:///tmp/not-a-clip.txt".utf8)
                )]
            ),
            ClipyFixtureHistory(
                id: "binary",
                title: "Binary Custom Title",
                createdAt: baseSeconds + 9,
                updateAt: baseSeconds + 9,
                deviceID: nil,
                assets: [ClipyFixtureAsset(
                    type: "public.data",
                    value: Data([0x00, 0x01, 0x02, 0x03])
                )]
            ),
            ClipyFixtureHistory(
                id: "blank",
                title: "Blank Custom Title",
                createdAt: baseSeconds + 10,
                updateAt: baseSeconds + 10,
                deviceID: nil,
                assets: [ClipyFixtureAsset(
                    type: "public.utf8-plain-text",
                    value: Data(" \n\t ".utf8)
                )]
            ),
            ClipyFixtureHistory(
                id: "no-assets",
                title: "Empty Custom Title",
                createdAt: baseSeconds + 11,
                updateAt: baseSeconds + 11,
                deviceID: nil,
                assets: []
            ),
        ]
        let folders: [ClipyFixtureFolder] = [
            ClipyFixtureFolder(
                id: "folder-personal",
                title: "个人",
                index: 1,
                enabled: false,
                snippets: [
                    ClipyFixtureSnippet(
                        id: "snippet-address",
                        title: "地址",
                        content: "   第一行\n  第二行 ",
                        index: 0,
                        enabled: true
                    ),
                ]
            ),
            ClipyFixtureFolder(
                id: "folder-work",
                title: "工作",
                index: 0,
                enabled: true,
                snippets: [
                    ClipyFixtureSnippet(
                        id: "snippet-existing",
                        title: "已有片段",
                        content: "保留内容",
                        index: 0,
                        enabled: true
                    ),
                    ClipyFixtureSnippet(
                        id: "snippet-signature-1",
                        title: "签名",
                        content: "第一版签名",
                        index: 1,
                        enabled: true
                    ),
                    ClipyFixtureSnippet(
                        id: "snippet-signature-2",
                        title: "签名",
                        content: "第二版签名",
                        index: 2,
                        enabled: false
                    ),
                ]
            ),
        ]
        try makeClipyDatabase(
            at: databaseURL,
            histories: histories,
            folders: folders,
            orphanAssets: [ClipyFixtureAsset(
                type: "public.utf8-plain-text",
                value: Data("Orphan Clipy asset".utf8)
            )]
        )

        model.refreshStorage()
        #expect(model.isClipyImportAvailable)
        #expect(model.clipyDatabaseURL == databaseURL)
        #expect(!model.isClipyLegacyRealmDetected)

        let preview = try await model.prepareClipyImport()
        #expect(preview.sourceURL == databaseURL)
        #expect(preview.historyEntries == 12)
        #expect(preview.snippetGroupCount == 2)
        #expect(preview.snippetCount == 4)
        #expect(preview.maxHistoryItems == 10_000)
        #expect(preview.maxHistoryAgeDays == 365)
        #expect(model.pendingClipyImport == preview)
        #expect(model.isImporting == false)
        let prompt = try #require(model.clipyImportPromptMessage)
        #expect(prompt.contains("待导入历史 12 条"))
        #expect(prompt.contains("片段分组 2 个（片段 4 条）"))
        #expect(prompt.contains("最多 10000 条"))
        #expect(prompt.contains("最多 365 天"))
        #expect(model.stats?.historyCount == 0)

        let report = try await model.confirmClipyImport()
        #expect(report.historyClipsImported == 7)
        #expect(report.pinnedClipsImported == 0)
        #expect(report.clipsDeduplicated == 0)
        #expect(report.clipsSkipped == 0)
        #expect(report.snippetGroupsCreated == 1)
        #expect(report.snippetGroupsMerged == 1)
        #expect(report.snippetsImported == 3)
        #expect(report.snippetsDeduplicated == 1)
        #expect(model.pendingClipyImport == nil)
        #expect(model.importErrorMessage == nil)
        #expect(model.lastImportReport == report)
        let result = try #require(model.lastClipyImportResult)
        #expect(result.skippedUnsupported == 5)
        #expect(result.totalSkipped == 5)
        let summary = try #require(model.importSummaryMessage)
        #expect(summary.contains("新增历史 7 条"))
        #expect(summary.contains("新建分组 1 个"))
        #expect(summary.contains("合并分组 1 个"))
        #expect(summary.contains("新增片段 3 条"))
        #expect(summary.contains("去重跳过 1 条"))
        #expect(summary.contains("跳过 5 条"))
        #expect(!summary.contains("新增置顶"))
        #expect(model.stats?.historyCount == 7)
        #expect(model.stats?.pinnedCount == 0)
        #expect(model.stats?.snippetGroupCount == 2)
        #expect(model.stats?.snippetCount == 4)

        let overview = try #require(store.overview)
        #expect(overview.pinned.isEmpty)
        let historyClips = overview.visibleHistory
        let plainClip = try #require(
            textClip(containing: "Clipy plain history", in: historyClips, store: store)
        )
        #expect(plainClip.createdAtMs == baseMs)
        #expect(plainClip.sourceApp == nil)
        #expect(plainClip.device == "MacBook-Pro")
        #expect(plainClip.zone == .history)
        let plainDate = utcDateString(milliseconds: baseMs, format: "yyyy-MM-dd/HHmmssSSS")
        #expect(plainClip.relativePath.hasPrefix("history/\(plainDate)_"))
        let plainSidecar = try sidecarText(for: plainClip, in: fixture.folderA)
        #expect(plainSidecar.contains("schema = 1"))
        #expect(plainSidecar.contains("created_at_ms = \(baseMs)"))
        #expect(plainSidecar.contains("device = \"MacBook-Pro\""))
        #expect(!plainSidecar.contains("Clipy Custom Title"))

        let rtfClip = try #require(
            textClip(containing: "Clipy rich text", in: historyClips, store: store)
        )
        #expect(rtfClip.createdAtMs == baseMs + 1_000)
        #expect(rtfClip.sourceApp == nil)
        #expect(rtfClip.device == nil)
        #expect(!sidecarExists(for: rtfClip, in: fixture.folderA))
        let htmlClip = try #require(
            textClip(containing: "Clipy html body", in: historyClips, store: store)
        )
        #expect(htmlClip.createdAtMs == baseMs + 2_000)
        let legacyClip = try #require(
            textClip(containing: "Legacy Clipy text", in: historyClips, store: store)
        )
        #expect(legacyClip.createdAtMs == baseMs + 6_000)

        let imageClips = historyClips.filter { $0.kind == .image }
        #expect(imageClips.count == 3)
        #expect(imageClips.allSatisfy { $0.relativePath.hasSuffix(".png") })
        #expect(Set(imageClips.map(\.createdAtMs)) == [
            baseMs + 3_000,
            baseMs + 4_000,
            baseMs + 5_000,
        ])
        for imageClip in imageClips {
            #expect(TestFixtures.isPNG(try store.clipImage(relativePath: imageClip.relativePath)))
        }

        let allText = try historyClips
            .filter { $0.kind == .text }
            .map { try store.clipText(relativePath: $0.relativePath) }
        #expect(!allText.contains { $0.contains("Orphan Clipy asset") })

        let groups = store.snippetGroups
        #expect(groups.map(\.name) == ["工作", "个人"])
        #expect(groups.map(\.enabled) == [true, false])
        #expect(store.snippets.contains {
            $0.summary.groupName == "工作"
                && $0.summary.title == "已有片段"
                && $0.body == "保留内容"
        })
        #expect(store.snippets.contains {
            $0.summary.title == "签名"
                && $0.body == "第一版签名"
                && $0.summary.enabled
                && $0.summary.order == 3
        })
        #expect(store.snippets.contains {
            $0.summary.title == "签名 (2)"
                && $0.body == "第二版签名"
                && !$0.summary.enabled
                && $0.summary.order == 4
        })
        #expect(store.snippets.contains {
            $0.summary.groupName == "个人"
                && $0.summary.title == "地址"
                && $0.body == "   第一行\n  第二行 "
                && $0.summary.order == 1
        })
    }

    @Test("Clipy import supports databases without createdAt and snapshots WAL companions")
    func clipyLegacySchemaAndWALSnapshot() async throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        let baseMs = (Int64(Date().timeIntervalSince1970) - 7_200) * 1_000
        let baseSeconds = baseMs / 1_000

        let legacyURL = fixture.root.appendingPathComponent("clipy-v1/sqlite.db")
        try makeClipyDatabase(
            at: legacyURL,
            histories: [
                ClipyFixtureHistory(
                    id: "legacy-schema",
                    title: "Ignored",
                    createdAt: baseSeconds + 999,
                    updateAt: baseSeconds,
                    deviceID: nil,
                    assets: [ClipyFixtureAsset(
                        type: "public.utf8-plain-text",
                        value: Data("Legacy schema text".utf8)
                    )]
                ),
            ],
            folders: [],
            includeCreatedAt: false
        )
        let legacyModel = PreferencesViewModel(
            store: store,
            preferences: fixture.preferences,
            clipyDatabaseCandidates: [legacyURL]
        )
        legacyModel.load()
        let legacySummary = try await legacyModel.prepareClipyImport()
        #expect(legacySummary.historyEntries == 1)
        let legacyReport = try await legacyModel.confirmClipyImport()
        #expect(legacyReport.historyClipsImported == 1)
        let legacyOverview = try #require(store.overview)
        let legacyClip = try #require(
            textClip(
                containing: "Legacy schema text",
                in: legacyOverview.visibleHistory,
                store: store
            )
        )
        #expect(legacyClip.createdAtMs == baseMs)

        let walURL = fixture.root.appendingPathComponent("clipy-wal/sqlite.db")
        let walDatabase = try openAndSeedClipyDatabase(
            at: walURL,
            histories: [
                ClipyFixtureHistory(
                    id: "wal-row",
                    title: "Ignored",
                    createdAt: baseSeconds + 10,
                    updateAt: baseSeconds + 10,
                    deviceID: nil,
                    assets: [ClipyFixtureAsset(
                        type: "public.utf8-plain-text",
                        value: Data("Uncheckpointed WAL text".utf8)
                    )]
                ),
            ],
            folders: [],
            journalMode: "WAL"
        )
        let walReport: ExternalImportReport
        do {
            defer { sqlite3_close(walDatabase) }
            #expect(FileManager.default.fileExists(atPath: walURL.path + "-wal"))
            let walModel = PreferencesViewModel(
                store: store,
                preferences: fixture.preferences,
                clipyDatabaseCandidates: [walURL]
            )
            walModel.load()
            let preview = try await walModel.prepareClipyImport()
            #expect(preview.historyEntries == 1)
            walReport = try await walModel.confirmClipyImport()
        }
        #expect(walReport.historyClipsImported == 1)
        let walOverview = try #require(store.overview)
        let walClip = textClip(
            containing: "Uncheckpointed WAL text",
            in: walOverview.visibleHistory,
            store: store
        )
        #expect(walClip?.createdAtMs == baseMs + 10_000)
    }

    @Test("Clipy import reports missing, corrupt and cancelled imports without leaving pending state")
    func clipyImportErrorFeedback() async throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        let missingURL = fixture.root.appendingPathComponent("missing/sqlite.db")
        let model = PreferencesViewModel(
            store: store,
            preferences: fixture.preferences,
            clipyDatabaseCandidates: [missingURL]
        )
        model.load()
        #expect(!model.isClipyImportAvailable)
        await #expect(throws: ClipyImportError.databaseNotFound) {
            try await model.prepareClipyImport()
        }
        #expect(model.importErrorMessage != nil)
        #expect(model.pendingClipyImport == nil)
        await #expect(throws: ClipyImportError.noPendingImport) {
            try await model.confirmClipyImport()
        }

        let corruptURL = fixture.root.appendingPathComponent("corrupt/sqlite.db")
        try FileManager.default.createDirectory(
            at: corruptURL.deletingLastPathComponent(),
            withIntermediateDirectories: true
        )
        try Data("not a sqlite database".utf8).write(to: corruptURL)
        await #expect(throws: ClipyImportError.self) {
            try await model.prepareClipyImport(from: corruptURL)
        }
        #expect(model.importErrorMessage != nil)
        #expect(model.pendingClipyImport == nil)

        let validURL = fixture.root.appendingPathComponent("valid/sqlite.db")
        try makeClipyDatabase(at: validURL, histories: [], folders: [])
        let preview = try await model.prepareClipyImport(from: validURL)
        #expect(preview.historyEntries == 0)
        #expect(preview.snippetGroupCount == 0)
        #expect(preview.snippetCount == 0)
        #expect(model.pendingClipyImport == preview)
        model.cancelClipyImport()
        #expect(model.pendingClipyImport == nil)
        await #expect(throws: ClipyImportError.noPendingImport) {
            try await model.confirmClipyImport()
        }

        _ = try await model.prepareClipyImport(from: validURL)
        let emptyReport = try await model.confirmClipyImport()
        #expect(emptyReport.historyClipsImported == 0)
        #expect(emptyReport.snippetsImported == 0)
        #expect(model.importSummaryMessage == "导入完成：未发现可导入的条目。")
    }

    // MARK: - Clipy test helpers

    private func makeClipyDatabase(
        at url: URL,
        histories: [ClipyFixtureHistory],
        folders: [ClipyFixtureFolder],
        includeCreatedAt: Bool = true,
        orphanAssets: [ClipyFixtureAsset] = [],
        journalMode: String? = nil
    ) throws {
        let database = try openAndSeedClipyDatabase(
            at: url,
            histories: histories,
            folders: folders,
            includeCreatedAt: includeCreatedAt,
            orphanAssets: orphanAssets,
            journalMode: journalMode
        )
        sqlite3_close(database)
    }

    private func openAndSeedClipyDatabase(
        at url: URL,
        histories: [ClipyFixtureHistory],
        folders: [ClipyFixtureFolder],
        includeCreatedAt: Bool = true,
        orphanAssets: [ClipyFixtureAsset] = [],
        journalMode: String? = nil
    ) throws -> OpaquePointer {
        try FileManager.default.createDirectory(
            at: url.deletingLastPathComponent(),
            withIntermediateDirectories: true
        )
        var opened: OpaquePointer?
        guard sqlite3_open_v2(
            url.path,
            &opened,
            SQLITE_OPEN_CREATE | SQLITE_OPEN_READWRITE,
            nil
        ) == SQLITE_OK, let database = opened else {
            throw ClipyFixtureError.sqlite("无法创建测试数据库")
        }
        var transferOwnership = false
        defer {
            if !transferOwnership {
                sqlite3_close(database)
            }
        }

        if let journalMode {
            try sqliteExec("PRAGMA journal_mode=\(journalMode);", database: database)
        }
        if journalMode == "WAL" {
            try sqliteExec("PRAGMA wal_autocheckpoint=0;", database: database)
        }

        let historySchema = includeCreatedAt
            ? """
              CREATE TABLE pasteboardHistories (
                  id TEXT PRIMARY KEY,
                  title TEXT NOT NULL,
                  ocrText TEXT,
                  pasteboardTypes TEXT NOT NULL,
                  createdAt INTEGER,
                  updateAt INTEGER NOT NULL,
                  deviceID TEXT
              )
              """
            : """
              CREATE TABLE pasteboardHistories (
                  id TEXT PRIMARY KEY,
                  title TEXT NOT NULL,
                  ocrText TEXT,
                  pasteboardTypes TEXT NOT NULL,
                  updateAt INTEGER NOT NULL,
                  deviceID TEXT
              )
              """
        try sqliteExec(
            """
            \(historySchema);
            CREATE TABLE pasteboardHistoryAssets (
                id TEXT PRIMARY KEY,
                pasteboardHistoryID TEXT NOT NULL,
                "index" INTEGER NOT NULL,
                pasteboardType TEXT NOT NULL,
                data BLOB NOT NULL
            );
            CREATE TABLE snippetFolders (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                "index" INTEGER NOT NULL,
                isEnabled INTEGER NOT NULL
            );
            CREATE TABLE snippets (
                id TEXT PRIMARY KEY,
                folderID TEXT NOT NULL,
                title TEXT NOT NULL,
                content TEXT NOT NULL,
                "index" INTEGER NOT NULL,
                isEnabled INTEGER NOT NULL
            );
            """,
            database: database
        )

        let historySQL = includeCreatedAt
            ? """
              INSERT INTO pasteboardHistories (
                  id, title, ocrText, pasteboardTypes, createdAt, updateAt, deviceID
              ) VALUES (?, ?, NULL, '[]', ?, ?, ?)
              """
            : """
              INSERT INTO pasteboardHistories (
                  id, title, ocrText, pasteboardTypes, updateAt, deviceID
              ) VALUES (?, ?, NULL, '[]', ?, ?)
              """
        let historyStatement = try makeClipyStatement(historySQL, database: database)
        defer { sqlite3_finalize(historyStatement) }
        for history in histories {
            sqlite3_reset(historyStatement)
            sqlite3_clear_bindings(historyStatement)
            bindText(history.id, index: 1, statement: historyStatement)
            bindText(history.title, index: 2, statement: historyStatement)
            if includeCreatedAt {
                bindClipyInt64(history.createdAt, index: 3, statement: historyStatement)
                bindClipyInt64(history.updateAt, index: 4, statement: historyStatement)
                bindText(history.deviceID, index: 5, statement: historyStatement)
            } else {
                bindClipyInt64(history.updateAt, index: 3, statement: historyStatement)
                bindText(history.deviceID, index: 4, statement: historyStatement)
            }
            guard sqlite3_step(historyStatement) == SQLITE_DONE else {
                throw ClipyFixtureError.sqlite(sqliteMessage(database))
            }
        }

        var assetPrimaryKey: Int64 = 1
        for history in histories {
            for (index, asset) in history.assets.enumerated() {
                try insertClipyAsset(
                    asset,
                    historyID: history.id,
                    index: index,
                    primaryKey: assetPrimaryKey,
                    database: database
                )
                assetPrimaryKey += 1
            }
        }
        for asset in orphanAssets {
            try insertClipyAsset(
                asset,
                historyID: "missing-history",
                index: 0,
                primaryKey: assetPrimaryKey,
                database: database
            )
            assetPrimaryKey += 1
        }

        let folderSQL = """
        INSERT INTO snippetFolders (id, title, "index", isEnabled) VALUES (?, ?, ?, ?)
        """
        let folderStatement = try makeClipyStatement(folderSQL, database: database)
        defer { sqlite3_finalize(folderStatement) }
        let snippetSQL = """
        INSERT INTO snippets (id, folderID, title, content, "index", isEnabled)
        VALUES (?, ?, ?, ?, ?, ?)
        """
        let snippetStatement = try makeClipyStatement(snippetSQL, database: database)
        defer { sqlite3_finalize(snippetStatement) }
        for folder in folders {
            sqlite3_reset(folderStatement)
            sqlite3_clear_bindings(folderStatement)
            bindText(folder.id, index: 1, statement: folderStatement)
            bindText(folder.title, index: 2, statement: folderStatement)
            sqlite3_bind_int(folderStatement, 3, Int32(folder.index))
            sqlite3_bind_int(folderStatement, 4, folder.enabled ? 1 : 0)
            guard sqlite3_step(folderStatement) == SQLITE_DONE else {
                throw ClipyFixtureError.sqlite(sqliteMessage(database))
            }
            for snippet in folder.snippets {
                sqlite3_reset(snippetStatement)
                sqlite3_clear_bindings(snippetStatement)
                bindText(snippet.id, index: 1, statement: snippetStatement)
                bindText(folder.id, index: 2, statement: snippetStatement)
                bindText(snippet.title, index: 3, statement: snippetStatement)
                bindText(snippet.content, index: 4, statement: snippetStatement)
                sqlite3_bind_int(snippetStatement, 5, Int32(snippet.index))
                sqlite3_bind_int(snippetStatement, 6, snippet.enabled ? 1 : 0)
                guard sqlite3_step(snippetStatement) == SQLITE_DONE else {
                    throw ClipyFixtureError.sqlite(sqliteMessage(database))
                }
            }
        }

        transferOwnership = true
        return database
    }

    private func makeClipyStatement(_ sql: String, database: OpaquePointer) throws -> OpaquePointer {
        var statement: OpaquePointer?
        guard sqlite3_prepare_v2(database, sql, -1, &statement, nil) == SQLITE_OK,
              let statement else {
            throw ClipyFixtureError.sqlite(sqliteMessage(database))
        }
        return statement
    }

    private func insertClipyAsset(
        _ asset: ClipyFixtureAsset,
        historyID: String,
        index: Int,
        primaryKey: Int64,
        database: OpaquePointer
    ) throws {
        let sql = """
        INSERT INTO pasteboardHistoryAssets (
            id, pasteboardHistoryID, "index", pasteboardType, data
        ) VALUES (?, ?, ?, ?, ?)
        """
        let statement = try makeClipyStatement(sql, database: database)
        defer { sqlite3_finalize(statement) }
        bindText("asset-\(primaryKey)", index: 1, statement: statement)
        bindText(historyID, index: 2, statement: statement)
        sqlite3_bind_int(statement, 3, Int32(index))
        bindText(asset.type, index: 4, statement: statement)
        asset.value.withUnsafeBytes { buffer in
            _ = sqlite3_bind_blob(
                statement,
                5,
                buffer.baseAddress,
                Int32(asset.value.count),
                sqliteTransient
            )
        }
        guard sqlite3_step(statement) == SQLITE_DONE else {
            throw ClipyFixtureError.sqlite(sqliteMessage(database))
        }
    }

    private func bindClipyInt64(_ value: Int64?, index: Int32, statement: OpaquePointer) {
        if let value {
            sqlite3_bind_int64(statement, index, value)
        } else {
            sqlite3_bind_null(statement, index)
        }
    }

    // MARK: - External Import (Maccy Storage.sqlite)

    @Test("Maccy default database paths prioritize the sandboxed container and fall back to Application Support")
    func maccyDefaultDatabasePaths() {
        let home = FileManager.default.homeDirectoryForCurrentUser
        #expect(PreferencesViewModel.defaultMaccyDatabaseURLs.map(\.path) == [
            home.appendingPathComponent(
                "Library/Containers/org.p0deje.Maccy/Data/Library/Application Support/Maccy/Storage.sqlite"
            ).path,
            home.appendingPathComponent("Library/Application Support/Maccy/Storage.sqlite").path,
        ])
    }

    @Test("Maccy detection visibility follows standard candidates and flags unreadable databases for picker authorization")
    func maccyDetectionVisibility() async throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        let sandboxURL = fixture.root.appendingPathComponent("sandbox/Storage.sqlite")
        let nonSandboxURL = fixture.root.appendingPathComponent("unsandboxed/Storage.sqlite")
        let model = PreferencesViewModel(
            store: store,
            preferences: fixture.preferences,
            maccyDatabaseCandidates: [sandboxURL, nonSandboxURL]
        )
        model.load()
        #expect(!model.isMaccyImportAvailable)
        #expect(model.maccyDatabaseURL == nil)
        #expect(!model.maccyImportNeedsAuthorization)

        try FileManager.default.createDirectory(
            at: nonSandboxURL.deletingLastPathComponent(),
            withIntermediateDirectories: true
        )
        try Data().write(to: nonSandboxURL)
        model.refreshStorage()
        #expect(model.isMaccyImportAvailable)
        #expect(model.maccyDatabaseURL == nonSandboxURL)
        #expect(!model.maccyImportNeedsAuthorization)

        try FileManager.default.createDirectory(
            at: sandboxURL.deletingLastPathComponent(),
            withIntermediateDirectories: true
        )
        try Data().write(to: sandboxURL)
        model.refreshStorage()
        #expect(model.isMaccyImportAvailable)
        #expect(model.maccyDatabaseURL == sandboxURL)
        #expect(!model.maccyImportNeedsAuthorization)

        try FileManager.default.setAttributes([.posixPermissions: 0o000], ofItemAtPath: sandboxURL.path)
        defer { try? FileManager.default.setAttributes([.posixPermissions: 0o644], ofItemAtPath: sandboxURL.path) }
        model.refreshStorage()
        #expect(model.isMaccyImportAvailable)
        #expect(model.maccyDatabaseURL == sandboxURL)
        #expect(model.maccyImportNeedsAuthorization)
        await #expect(throws: MaccyImportError.authorizationRequired) {
            try await model.prepareMaccyImport()
        }
        #expect(model.importErrorMessage != nil)
        #expect(model.pendingMaccyImport == nil)
        await #expect(throws: MaccyImportError.authorizationRequired) {
            try await model.prepareMaccyImport(from: sandboxURL)
        }
        #expect(model.maccyImportNeedsAuthorization)

        try FileManager.default.setAttributes([.posixPermissions: 0o644], ofItemAtPath: sandboxURL.path)
        try FileManager.default.removeItem(at: sandboxURL)
        model.refreshStorage()
        #expect(model.isMaccyImportAvailable)
        #expect(model.maccyDatabaseURL == nonSandboxURL)
        #expect(!model.maccyImportNeedsAuthorization)

        try FileManager.default.removeItem(at: nonSandboxURL)
        model.refreshStorage()
        #expect(!model.isMaccyImportAvailable)
        #expect(model.maccyDatabaseURL == nil)
    }

    @Test("Importing Maccy Storage.sqlite converts formats, maps pins, preserves timestamp and provenance, filters orphans, and deduplicates")
    func importMaccyStorageEndToEnd() async throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        let databaseURL = fixture.root.appendingPathComponent("maccy/Storage.sqlite")
        let baseMs = (Int64(Date().timeIntervalSince1970) - 3_600) * 1_000
        func coreDataTimestamp(_ unixMs: Int64) -> Double {
            Double(unixMs) / 1_000.0 - 978_307_200.0
        }
        let heic = try #require(makeHEICData())
        let items: [MaccyFixtureItem] = [
            MaccyFixtureItem(
                primaryKey: 1984,
                application: "com.example.editor",
                firstCopiedAt: coreDataTimestamp(baseMs - 5_000),
                lastCopiedAt: coreDataTimestamp(baseMs),
                pin: nil,
                title: "Maccy Custom Title",
                contents: [MaccyFixtureContent(type: "public.utf8-plain-text", value: Data("Plain history text".utf8))]
            ),
            MaccyFixtureItem(
                primaryKey: 1985,
                application: "com.example.editor",
                firstCopiedAt: coreDataTimestamp(baseMs + 5_000),
                lastCopiedAt: coreDataTimestamp(baseMs + 5_000),
                pin: "b",
                title: "Pinned Custom Title",
                contents: [MaccyFixtureContent(type: "public.utf8-plain-text", value: Data("Pinned plain text".utf8))]
            ),
            MaccyFixtureItem(
                primaryKey: 1986,
                application: "com.example.note",
                firstCopiedAt: coreDataTimestamp(baseMs + 1_000),
                lastCopiedAt: nil,
                pin: "",
                title: "RTF Custom Title",
                contents: [MaccyFixtureContent(
                    type: "public.rtf",
                    value: Data(#"{\rtf1\ansi\deff0 Rich text body}"#.utf8)
                )]
            ),
            MaccyFixtureItem(
                primaryKey: 1987,
                application: nil,
                firstCopiedAt: coreDataTimestamp(baseMs + 2_000),
                lastCopiedAt: coreDataTimestamp(baseMs + 2_000),
                pin: nil,
                title: "HTML Custom Title",
                contents: [MaccyFixtureContent(
                    type: "public.html",
                    value: Data("<html><body><p>HTML <b>body</b> text</p></body></html>".utf8)
                )]
            ),
            MaccyFixtureItem(
                primaryKey: 1988,
                application: "com.apple.Preview",
                firstCopiedAt: coreDataTimestamp(baseMs + 3_000),
                lastCopiedAt: coreDataTimestamp(baseMs + 3_000),
                pin: nil,
                title: "TIFF Custom Title",
                contents: [MaccyFixtureContent(type: "public.tiff", value: TestFixtures.tiffData())]
            ),
            MaccyFixtureItem(
                primaryKey: 1989,
                application: nil,
                firstCopiedAt: coreDataTimestamp(baseMs + 4_000),
                lastCopiedAt: coreDataTimestamp(baseMs + 4_000),
                pin: nil,
                title: "HEIC Custom Title",
                contents: [MaccyFixtureContent(type: "public.heic", value: heic)]
            ),
            MaccyFixtureItem(
                primaryKey: 1990,
                application: nil,
                firstCopiedAt: coreDataTimestamp(baseMs + 5_000),
                lastCopiedAt: coreDataTimestamp(baseMs + 5_000),
                pin: nil,
                title: "PDF Custom Title",
                contents: [MaccyFixtureContent(type: "com.adobe.pdf", value: Data("%PDF-1.4\n".utf8))]
            ),
            MaccyFixtureItem(
                primaryKey: 1991,
                application: nil,
                firstCopiedAt: coreDataTimestamp(baseMs + 6_000),
                lastCopiedAt: coreDataTimestamp(baseMs + 6_000),
                pin: nil,
                title: "File Custom Title",
                contents: [MaccyFixtureContent(type: "public.file-url", value: Data("file:///tmp/not-a-clip.txt".utf8))]
            ),
            MaccyFixtureItem(
                primaryKey: 1992,
                application: nil,
                firstCopiedAt: coreDataTimestamp(baseMs + 7_000),
                lastCopiedAt: coreDataTimestamp(baseMs + 7_000),
                pin: nil,
                title: "Binary Custom Title",
                contents: [MaccyFixtureContent(type: "public.data", value: Data([0x00, 0x01, 0x02, 0x03]))]
            ),
            MaccyFixtureItem(
                primaryKey: 1993,
                application: nil,
                firstCopiedAt: coreDataTimestamp(baseMs + 8_000),
                lastCopiedAt: coreDataTimestamp(baseMs + 8_000),
                pin: nil,
                title: "Blank Custom Title",
                contents: [MaccyFixtureContent(type: "public.utf8-plain-text", value: Data(" \n\t ".utf8))]
            ),
        ]
        try makeMaccyDatabase(
            at: databaseURL,
            items: items,
            orphanContents: [MaccyFixtureContent(type: "public.utf8-plain-text", value: Data("Orphan content text".utf8))],
            danglingContents: [MaccyFixtureContent(type: "public.utf8-plain-text", value: Data("Dangling content text".utf8))]
        )

        let model = PreferencesViewModel(
            store: store,
            preferences: fixture.preferences,
            maccyDatabaseCandidates: [databaseURL]
        )
        model.load()
        #expect(model.isMaccyImportAvailable)
        #expect(model.maccyDatabaseURL == databaseURL)
        #expect(!model.maccyImportNeedsAuthorization)
        #expect(model.importSummaryMessage == nil)

        let preview = try await model.prepareMaccyImport()
        #expect(preview.sourceURL == databaseURL)
        #expect(preview.totalEntries == 10)
        #expect(preview.pinnedEntries == 1)
        #expect(preview.historyEntries == 9)
        #expect(preview.maxHistoryItems == 10_000)
        #expect(preview.maxHistoryAgeDays == 365)
        #expect(model.pendingMaccyImport == preview)
        #expect(model.isImporting == false)
        let prompt = try #require(model.maccyImportPromptMessage)
        #expect(prompt.contains("待导入 10 条"))
        #expect(prompt.contains("历史 9 条"))
        #expect(prompt.contains("置顶 1 条"))
        #expect(prompt.contains("最多 10000 条"))
        #expect(prompt.contains("最多 365 天"))
        #expect(model.stats?.historyCount == 0)

        let report = try await model.confirmMaccyImport()
        #expect(report.historyClipsImported == 5)
        #expect(report.pinnedClipsImported == 1)
        #expect(report.clipsDeduplicated == 0)
        #expect(report.clipsSkipped == 0)
        #expect(report.historyClipsPrunedByGc == 0)
        #expect(model.pendingMaccyImport == nil)
        #expect(model.importErrorMessage == nil)
        #expect(model.lastImportReport == report)
        let result = try #require(model.lastMaccyImportResult)
        #expect(result.skippedUnsupported == 4)
        #expect(result.totalSkipped == 4)
        let summary = try #require(model.importSummaryMessage)
        #expect(summary.contains("新增历史 5 条"))
        #expect(summary.contains("新增置顶 1 条"))
        #expect(summary.contains("跳过 4 条"))
        #expect(!summary.contains("去重跳过"))
        #expect(model.stats?.historyCount == 5)
        #expect(model.stats?.pinnedCount == 1)

        let overview = try #require(store.overview)
        #expect(overview.visibleHistory.count == 5)
        #expect(overview.pinned.count == 1)
        let historyClips = overview.visibleHistory
        let plainClip = try #require(textClip(containing: "Plain history text", in: historyClips, store: store))
        #expect(plainClip.createdAtMs == baseMs)
        #expect(plainClip.sourceApp == "com.example.editor")
        #expect(plainClip.zone == .history)
        let pinnedClip = try #require(textClip(containing: "Pinned plain text", in: overview.pinned, store: store))
        #expect(pinnedClip.createdAtMs == baseMs + 5_000)
        #expect(pinnedClip.sourceApp == "com.example.editor")
        #expect(pinnedClip.zone == .pinned)
        let rtfClip = try #require(textClip(containing: "Rich text body", in: historyClips, store: store))
        #expect(rtfClip.createdAtMs == baseMs + 1_000)
        #expect(rtfClip.sourceApp == "com.example.note")
        let htmlClip = try #require(textClip(containing: "HTML body text", in: historyClips, store: store))
        #expect(htmlClip.createdAtMs == baseMs + 2_000)
        #expect(htmlClip.sourceApp == nil)

        let imageClips = historyClips.filter { $0.kind == .image }
        #expect(imageClips.count == 2)
        #expect(imageClips.allSatisfy { $0.relativePath.hasSuffix(".png") })
        #expect(Set(imageClips.map(\.createdAtMs)) == [baseMs + 3_000, baseMs + 4_000])
        for imageClip in imageClips {
            #expect(TestFixtures.isPNG(try store.clipImage(relativePath: imageClip.relativePath)))
        }

        let historyDate = utcDateString(milliseconds: baseMs, format: "yyyy-MM-dd/HHmmssSSS")
        #expect(plainClip.relativePath.hasPrefix("history/\(historyDate)_"))
        #expect(rtfClip.relativePath.hasPrefix("history/\(utcDateString(milliseconds: baseMs + 1_000, format: "yyyy-MM-dd/HHmmssSSS"))_"))
        let pinnedDate = utcDateString(milliseconds: baseMs + 5_000, format: "yyyyMMdd'T'HHmmssSSS'Z'")
        #expect(pinnedClip.relativePath.hasPrefix("pinned/\(pinnedDate)_"))

        let plainSidecar = try sidecarText(for: plainClip, in: fixture.folderA)
        #expect(plainSidecar.contains("schema = 1"))
        #expect(plainSidecar.contains("created_at_ms = \(baseMs)"))
        #expect(plainSidecar.contains("source_app = \"com.example.editor\""))
        #expect(!plainSidecar.contains("Maccy Custom Title"))
        #expect(!plainSidecar.contains("title"))
        #expect(!plainSidecar.contains("pin"))
        let pinnedSidecar = try sidecarText(for: pinnedClip, in: fixture.folderA)
        #expect(pinnedSidecar.contains("created_at_ms = \(baseMs + 5_000)"))
        #expect(pinnedSidecar.contains("source_app = \"com.example.editor\""))
        #expect(!pinnedSidecar.contains("Pinned Custom Title"))
        #expect(!pinnedSidecar.contains("pin"))
        #expect(!sidecarExists(for: htmlClip, in: fixture.folderA))

        let allText = try historyClips
            .filter { $0.kind == .text }
            .map { try store.clipText(relativePath: $0.relativePath) }
        #expect(!allText.contains { $0.contains("Orphan content text") || $0.contains("Dangling content text") })

        _ = try await model.prepareMaccyImport(from: databaseURL)
        let secondReport = try await model.confirmMaccyImport()
        #expect(secondReport.historyClipsImported == 0)
        #expect(secondReport.pinnedClipsImported == 0)
        #expect(secondReport.clipsDeduplicated == 6)
        #expect(secondReport.clipsSkipped == 0)
        #expect(model.lastMaccyImportResult?.skippedUnsupported == 4)
        let secondSummary = try #require(model.importSummaryMessage)
        #expect(secondSummary.contains("去重跳过 6 条"))
        #expect(secondSummary.contains("跳过 4 条"))
        #expect(!secondSummary.contains("新增历史"))
        #expect(!secondSummary.contains("新增置顶"))
        #expect(model.stats?.historyCount == 5)
        #expect(model.stats?.pinnedCount == 1)
    }

    @Test("Maccy import reports missing, corrupt and cancelled imports without leaving pending state")
    func maccyImportErrorFeedback() async throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        let missingURL = fixture.root.appendingPathComponent("missing/Storage.sqlite")
        let model = PreferencesViewModel(
            store: store,
            preferences: fixture.preferences,
            maccyDatabaseCandidates: [missingURL]
        )
        model.load()
        #expect(!model.isMaccyImportAvailable)
        await #expect(throws: MaccyImportError.databaseNotFound) {
            try await model.prepareMaccyImport()
        }
        #expect(model.importErrorMessage != nil)
        #expect(model.pendingMaccyImport == nil)
        await #expect(throws: MaccyImportError.noPendingImport) {
            try await model.confirmMaccyImport()
        }

        let corruptURL = fixture.root.appendingPathComponent("corrupt/Storage.sqlite")
        try FileManager.default.createDirectory(
            at: corruptURL.deletingLastPathComponent(),
            withIntermediateDirectories: true
        )
        try Data("not a sqlite database".utf8).write(to: corruptURL)
        await #expect(throws: MaccyImportError.self) {
            try await model.prepareMaccyImport(from: corruptURL)
        }
        #expect(model.importErrorMessage != nil)
        #expect(model.pendingMaccyImport == nil)

        let validURL = fixture.root.appendingPathComponent("valid/Storage.sqlite")
        try makeMaccyDatabase(at: validURL, items: [], orphanContents: [], danglingContents: [])
        let preview = try await model.prepareMaccyImport(from: validURL)
        #expect(preview.totalEntries == 0)
        #expect(preview.pinnedEntries == 0)
        #expect(preview.historyEntries == 0)
        #expect(model.pendingMaccyImport == preview)
        model.cancelMaccyImport()
        #expect(model.pendingMaccyImport == nil)
        await #expect(throws: MaccyImportError.noPendingImport) {
            try await model.confirmMaccyImport()
        }

        _ = try await model.prepareMaccyImport(from: validURL)
        let emptyReport = try await model.confirmMaccyImport()
        #expect(emptyReport.historyClipsImported == 0)
        #expect(emptyReport.pinnedClipsImported == 0)
        #expect(model.importSummaryMessage == "导入完成：未发现可导入的条目。")
    }

    @Test("Streaming chunked import deduplicates across chunks, supports HTML fallback on background task, and trims memory immediately")
    func chunkedStreamingImportDedupsAcrossChunksHandlesHTMLFallbackAndTrimsMemory() async throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }

        let databaseURL = fixture.root.appendingPathComponent("maccy-chunked/Storage.sqlite")
        let baseMs = (Int64(Date().timeIntervalSince1970) - 3_600) * 1_000
        let items: [MaccyFixtureItem] = (0..<26).map { index in
            let timestamp = Double(baseMs + Int64(index) * 1_000) / 1_000.0 - 978_307_200.0
            let contents: [MaccyFixtureContent]
            if index == 24 {
                // HTML-only fallback row in chunk 2 must hop safely to MainActor without asserting.
                contents = [
                    MaccyFixtureContent(
                        type: "public.html",
                        value: Data("<html><body><p>Chunked <b>HTML</b> fallback</p></body></html>".utf8)
                    ),
                ]
            } else if index == 25 {
                // Duplicate of item 0 across the 20-item chunk boundary.
                contents = [
                    MaccyFixtureContent(
                        type: "public.utf8-plain-text",
                        value: Data("Chunked item 0".utf8)
                    ),
                ]
            } else {
                contents = [
                    MaccyFixtureContent(
                        type: "public.utf8-plain-text",
                        value: Data("Chunked item \(index)".utf8)
                    ),
                ]
            }
            return MaccyFixtureItem(
                primaryKey: Int64(index + 1),
                application: nil,
                firstCopiedAt: timestamp,
                lastCopiedAt: timestamp,
                pin: nil,
                title: nil,
                contents: contents
            )
        }
        try makeMaccyDatabase(at: databaseURL, items: items, orphanContents: [], danglingContents: [])

        let model = PreferencesViewModel(
            store: store,
            preferences: fixture.preferences,
            maccyDatabaseCandidates: [databaseURL]
        )
        model.load()
        #expect(store.lastMemoryTrimDate == nil)

        let preview = try await model.prepareMaccyImport(from: databaseURL)
        #expect(preview.totalEntries == 26)

        let report = try await model.confirmMaccyImport()
        #expect(report.historyClipsImported == 25)
        #expect(report.clipsDeduplicated == 1)
        #expect(model.isImporting == false)
        #expect(model.importProgressMessage == nil)
        #expect(store.lastMemoryTrimDate != nil)
        #expect(store.stats?.historyCount == 25)

        let overview = try #require(store.overview)
        let htmlClip = textClip(containing: "Chunked HTML fallback", in: overview.visibleHistory, store: store)
        #expect(htmlClip != nil)
    }

    @Test("Chunked import session abort reconciles already-written files without rolling them back")
    func chunkedSessionAbortReconcilesPersistedFilesAndSupportsDeduplicatedRetry() throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }

        let baseMs = (Int64(Date().timeIntervalSince1970) - 1_200) * 1_000
        let session = try store.beginExternalImportSession()
        try session.importChunk(
            request: ExternalImportRequest(
                clips: [
                    ExternalImportClip(
                        zone: .history,
                        payload: .text("Persisted chunk clip A"),
                        createdAtMs: baseMs,
                        sidecar: .disabled
                    ),
                    ExternalImportClip(
                        zone: .history,
                        payload: .text("Persisted chunk clip B"),
                        createdAtMs: baseMs + 1_000,
                        sidecar: .disabled
                    ),
                ],
                snippetGroups: [],
                clipySnippetsXml: nil
            )
        )
        store.refresh()
        #expect(store.stats?.historyCount == 0)

        #expect(throws: CoreError.self) {
            try session.importChunk(
                request: ExternalImportRequest(
                    clips: [],
                    snippetGroups: [],
                    clipySnippetsXml: "<folders><unclosed>"
                )
            )
        }
        try session.abort()
        store.refresh()
        #expect(store.stats?.historyCount == 2)

        let retry = try store.beginExternalImportSession()
        try retry.importChunk(
            request: ExternalImportRequest(
                clips: [
                    ExternalImportClip(
                        zone: .history,
                        payload: .text("Persisted chunk clip A"),
                        createdAtMs: baseMs,
                        sidecar: .disabled
                    ),
                    ExternalImportClip(
                        zone: .history,
                        payload: .text("Persisted chunk clip C"),
                        createdAtMs: baseMs + 2_000,
                        sidecar: .disabled
                    ),
                ],
                snippetGroups: [],
                clipySnippetsXml: nil
            )
        )
        let retryReport = try retry.finish()
        #expect(retryReport.historyClipsImported == 1)
        #expect(retryReport.clipsDeduplicated == 1)
    }

    @Test("Background import disables conflicting actions while active and completes even after window closes")
    func backgroundImportEnforcesMutualExclusionAndSurvivesWindowClose() async throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }

        let databaseURL = fixture.root.appendingPathComponent("maccy-mutex/Storage.sqlite")
        let tiffData = makeLargeTIFFData(width: 256, height: 256)
        let baseMs = (Int64(Date().timeIntervalSince1970) - 2_000) * 1_000
        let items: [MaccyFixtureItem] = (0..<32).map { index in
            let timestamp = Double(baseMs + Int64(index) * 1_000) / 1_000.0 - 978_307_200.0
            return MaccyFixtureItem(
                primaryKey: Int64(index + 1),
                application: "com.example.preview",
                firstCopiedAt: timestamp,
                lastCopiedAt: timestamp,
                pin: nil,
                title: nil,
                contents: [
                    MaccyFixtureContent(type: "public.tiff", value: tiffData),
                    MaccyFixtureContent(type: "public.utf8-plain-text", value: Data("Fallback text \(index)".utf8)),
                ]
            )
        }
        try makeMaccyDatabase(at: databaseURL, items: items, orphanContents: [], danglingContents: [])

        let controller = PreferencesWindowController(
            store: store,
            preferences: fixture.preferences,
            notifyShortcutsChanged: {}
        )
        let model = controller.model
        model.load()
        _ = try await model.prepareMaccyImport(from: databaseURL)
        controller.show()

        model.startMaccyImport()
        let startedDeadline = Date().addingTimeInterval(5)
        while !model.isImporting && model.lastImportReport == nil && Date() < startedDeadline {
            await Task.yield()
        }

        if model.isImporting {
            let originalPath = store.syncFolderPath
            model.switchSyncFolder(to: fixture.folderB)
            #expect(store.syncFolderPath == originalPath)
            #expect(model.lastError == PreferencesActionError.importInProgress.errorDescription)

            model.useDefaultSyncFolder()
            #expect(store.syncFolderPath == originalPath)

            #expect(throws: PreferencesActionError.importInProgress) {
                try model.rebuildLocalCache()
            }
            if model.isImporting {
                await #expect(throws: PreferencesActionError.importInProgress) {
                    try await model.confirmMaccyImport()
                }
            }
            if model.isImporting {
                await #expect(throws: PreferencesActionError.importInProgress) {
                    try await model.prepareMaccyImport(from: databaseURL)
                }
            }
            if model.isImporting {
                await #expect(throws: PreferencesActionError.importInProgress) {
                    try await model.prepareClipyImport(from: databaseURL)
                }
            }
        }

        // Closing the Settings window must not cancel or abort the background import.
        controller.close()

        let completionDeadline = Date().addingTimeInterval(20)
        while model.isImporting && Date() < completionDeadline {
            try await Task.sleep(for: .milliseconds(20))
        }
        #expect(!model.isImporting)
        #expect(model.lastImportReport?.historyClipsImported == 1) // Identical TIFF image dedups to 1 unique clip.
        #expect(model.lastImportReport?.clipsDeduplicated == 31)
        #expect(store.lastMemoryTrimDate != nil)
    }

    @Test("Streaming multi-format Maccy import stays within the memory guard")
    func streamingExternalImportStaysWithinMemoryGuard() async throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }

        let databaseURL = fixture.root.appendingPathComponent("maccy-guard/Storage.sqlite")
        let baseMs = (Int64(Date().timeIntervalSince1970) - 5_000) * 1_000
        try autoreleasepool {
            let rtfFiller = Data(("{\\rtf1\\ansi\\deff0 " + String(repeating: "unused rich text ", count: 8_000) + "}").utf8)
            let htmlFiller = Data(("<html><body><p>" + String(repeating: "unused html ", count: 8_000) + "</p></body></html>").utf8)

            // 28 multi-format image entries (~400 KB PNG + ~1.5 MB TIFF + RTF + HTML each => ~60 MB SQLite BLOBs).
            let items: [MaccyFixtureItem] = (0..<28).map { index in
                let timestamp = Double(baseMs + Int64(index) * 1_000) / 1_000.0 - 978_307_200.0
                let png = makeNoisyPNGData(seed: UInt32(index + 1), width: 320, height: 320)
                let tiff = makeLargeTIFFData(width: 600, height: 600)
                return MaccyFixtureItem(
                    primaryKey: Int64(index + 1),
                    application: "com.example.design",
                    firstCopiedAt: timestamp,
                    lastCopiedAt: timestamp,
                    pin: nil,
                    title: nil,
                    contents: [
                        MaccyFixtureContent(type: "public.png", value: png),
                        MaccyFixtureContent(type: "public.tiff", value: tiff),
                        MaccyFixtureContent(type: "public.rtf", value: rtfFiller),
                        MaccyFixtureContent(type: "public.html", value: htmlFiller),
                    ]
                )
            }
            try makeMaccyDatabase(at: databaseURL, items: items, orphanContents: [], danglingContents: [])
        }

        let model = PreferencesViewModel(
            store: store,
            preferences: fixture.preferences,
            maccyDatabaseCandidates: [databaseURL]
        )
        model.load()
        _ = try await model.prepareMaccyImport(from: databaseURL)

        let baselineBytes = currentPhysicalFootprintBytes() ?? 0
        final class PeakTracker: @unchecked Sendable {
            private let lock = NSLock()
            private var peak: UInt64
            private var stopped = false

            init(_ initial: UInt64) {
                self.peak = initial
            }

            func record(_ sample: UInt64) {
                lock.lock()
                if sample > peak { peak = sample }
                lock.unlock()
            }

            func stop() -> UInt64 {
                lock.lock()
                stopped = true
                let result = peak
                lock.unlock()
                return result
            }

            var isStopped: Bool {
                lock.lock()
                let value = stopped
                lock.unlock()
                return value
            }
        }

        let tracker = PeakTracker(baselineBytes)
        let sampler = Task.detached(priority: .utility) {
            while !tracker.isStopped {
                if let sample = Self.readPhysicalFootprintBytes() {
                    tracker.record(sample)
                }
                try? await Task.sleep(for: .milliseconds(10))
            }
        }

        let report = try await model.confirmMaccyImport()
        let peakBytes = tracker.stop()
        sampler.cancel()
        let afterTrimBytes = currentPhysicalFootprintBytes() ?? 0

        let megabyte = 1024.0 * 1024.0
        let baselineMB = Double(baselineBytes) / megabyte
        let peakMB = Double(peakBytes) / megabyte
        let afterTrimMB = Double(afterTrimBytes) / megabyte
        print(
            String(
                format: "Maccy streaming import memory: baseline=%.1f MB, peak=%.1f MB, delta=+%.1f MB, afterTrim=%.1f MB",
                baselineMB,
                peakMB,
                max(0, peakMB - baselineMB),
                afterTrimMB
            )
        )

        #expect(report.historyClipsImported == 28)
        #expect(store.lastMemoryTrimDate != nil)
        // Runaway-allocation guard for this fixture, not a product memory promise.
        #expect(peakMB < 200.0)
    }

    // MARK: - Maccy test helpers

    private func makeMaccyDatabase(
        at url: URL,
        items: [MaccyFixtureItem],
        orphanContents: [MaccyFixtureContent],
        danglingContents: [MaccyFixtureContent]
    ) throws {
        try FileManager.default.createDirectory(
            at: url.deletingLastPathComponent(),
            withIntermediateDirectories: true
        )
        var database: OpaquePointer?
        guard sqlite3_open_v2(
            url.path,
            &database,
            SQLITE_OPEN_CREATE | SQLITE_OPEN_READWRITE,
            nil
        ) == SQLITE_OK, let database else {
            throw MaccyFixtureError.sqlite("无法创建测试数据库")
        }
        defer { sqlite3_close(database) }

        try sqliteExec(
            """
            CREATE TABLE ZHISTORYITEM (
                Z_PK INTEGER PRIMARY KEY,
                ZAPPLICATION TEXT,
                ZFIRSTCOPIEDAT REAL,
                ZLASTCOPIEDAT REAL,
                ZNUMBEROFCOPIES INTEGER,
                ZPIN TEXT,
                ZTITLE TEXT
            );
            CREATE TABLE ZHISTORYITEMCONTENT (
                Z_PK INTEGER PRIMARY KEY,
                ZTYPE TEXT,
                ZVALUE BLOB,
                ZITEM INTEGER
            );
            """,
            database: database
        )

        let itemSQL = """
        INSERT INTO ZHISTORYITEM (
            Z_PK, ZAPPLICATION, ZFIRSTCOPIEDAT, ZLASTCOPIEDAT, ZNUMBEROFCOPIES, ZPIN, ZTITLE
        ) VALUES (?, ?, ?, ?, 1, ?, ?)
        """
        var itemStatement: OpaquePointer?
        guard sqlite3_prepare_v2(database, itemSQL, -1, &itemStatement, nil) == SQLITE_OK,
              let itemStatement else {
            throw MaccyFixtureError.sqlite(sqliteMessage(database))
        }
        defer { sqlite3_finalize(itemStatement) }
        for item in items {
            sqlite3_reset(itemStatement)
            sqlite3_clear_bindings(itemStatement)
            sqlite3_bind_int64(itemStatement, 1, item.primaryKey)
            bindText(item.application, index: 2, statement: itemStatement)
            bindDouble(item.firstCopiedAt, index: 3, statement: itemStatement)
            bindDouble(item.lastCopiedAt, index: 4, statement: itemStatement)
            bindText(item.pin, index: 5, statement: itemStatement)
            bindText(item.title, index: 6, statement: itemStatement)
            guard sqlite3_step(itemStatement) == SQLITE_DONE else {
                throw MaccyFixtureError.sqlite(sqliteMessage(database))
            }
        }

        var nextContentPrimaryKey: Int64 = 1
        for item in items {
            for content in item.contents {
                try insertMaccyContent(
                    content,
                    itemKey: item.primaryKey,
                    primaryKey: nextContentPrimaryKey,
                    database: database
                )
                nextContentPrimaryKey += 1
            }
        }
        for content in orphanContents {
            try insertMaccyContent(
                content,
                itemKey: nil,
                primaryKey: nextContentPrimaryKey,
                database: database
            )
            nextContentPrimaryKey += 1
        }
        for content in danglingContents {
            try insertMaccyContent(
                content,
                itemKey: 999_999,
                primaryKey: nextContentPrimaryKey,
                database: database
            )
            nextContentPrimaryKey += 1
        }
    }

    private func insertMaccyContent(
        _ content: MaccyFixtureContent,
        itemKey: Int64?,
        primaryKey: Int64,
        database: OpaquePointer
    ) throws {
        let sql = "INSERT INTO ZHISTORYITEMCONTENT (Z_PK, ZTYPE, ZVALUE, ZITEM) VALUES (?, ?, ?, ?)"
        var statement: OpaquePointer?
        guard sqlite3_prepare_v2(database, sql, -1, &statement, nil) == SQLITE_OK,
              let statement else {
            throw MaccyFixtureError.sqlite(sqliteMessage(database))
        }
        defer { sqlite3_finalize(statement) }
        sqlite3_bind_int64(statement, 1, primaryKey)
        bindText(content.type, index: 2, statement: statement)
        content.value.withUnsafeBytes { buffer in
            _ = sqlite3_bind_blob(
                statement,
                3,
                buffer.baseAddress,
                Int32(content.value.count),
                sqliteTransient
            )
        }
        if let itemKey {
            sqlite3_bind_int64(statement, 4, itemKey)
        } else {
            sqlite3_bind_null(statement, 4)
        }
        guard sqlite3_step(statement) == SQLITE_DONE else {
            throw MaccyFixtureError.sqlite(sqliteMessage(database))
        }
    }

    private func sqliteExec(_ sql: String, database: OpaquePointer) throws {
        var errorPointer: UnsafeMutablePointer<CChar>?
        let rc = sqlite3_exec(database, sql, nil, nil, &errorPointer)
        guard rc == SQLITE_OK else {
            let message = errorPointer.map { String(cString: $0) } ?? sqliteMessage(database)
            sqlite3_free(errorPointer)
            throw MaccyFixtureError.sqlite(message)
        }
    }

    private func sqliteMessage(_ database: OpaquePointer) -> String {
        String(cString: sqlite3_errmsg(database))
    }

    private func bindText(_ value: String?, index: Int32, statement: OpaquePointer) {
        if let value {
            value.withCString { pointer in
                _ = sqlite3_bind_text(statement, index, pointer, -1, sqliteTransient)
            }
        } else {
            sqlite3_bind_null(statement, index)
        }
    }

    private func bindDouble(_ value: Double?, index: Int32, statement: OpaquePointer) {
        if let value {
            sqlite3_bind_double(statement, index, value)
        } else {
            sqlite3_bind_null(statement, index)
        }
    }

    private func makeHEICData() -> Data? {
        guard let bitmap = NSBitmapImageRep(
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
        ) else {
            return nil
        }
        let color = NSColor(deviceRed: 0.8, green: 0.1, blue: 0.2, alpha: 1)
        for y in 0..<2 {
            for x in 0..<2 {
                bitmap.setColor(color, atX: x, y: y)
            }
        }
        guard let sourceData = bitmap.representation(using: .tiff, properties: [:]),
              let source = CGImageSourceCreateWithData(sourceData as CFData, nil),
              let image = CGImageSourceCreateImageAtIndex(source, 0, nil) else {
            return nil
        }
        let output = NSMutableData()
        guard let destination = CGImageDestinationCreateWithData(
            output as CFMutableData,
            UTType.heic.identifier as CFString,
            1,
            nil
        ) else {
            return nil
        }
        CGImageDestinationAddImage(destination, image, nil)
        guard CGImageDestinationFinalize(destination) else {
            return nil
        }
        return output as Data
    }

    private func textClip(
        containing needle: String,
        in clips: [ClipSummary],
        store: FoldclipStore
    ) -> ClipSummary? {
        clips.first { clip in
            clip.kind == .text
                && ((try? store.clipText(relativePath: clip.relativePath))?.contains(needle) ?? false)
        }
    }

    private func utcDateString(milliseconds: Int64, format: String) -> String {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.timeZone = TimeZone(identifier: "UTC")
        formatter.dateFormat = format
        return formatter.string(from: Date(timeIntervalSince1970: Double(milliseconds) / 1_000.0))
    }

    private func sidecarURL(for clip: ClipSummary, in folder: URL) -> URL {
        folder
            .appendingPathComponent(clip.relativePath)
            .deletingPathExtension()
            .appendingPathExtension("meta.toml")
    }

    private func sidecarText(for clip: ClipSummary, in folder: URL) throws -> String {
        try String(contentsOf: sidecarURL(for: clip, in: folder), encoding: .utf8)
    }

    private func sidecarExists(for clip: ClipSummary, in folder: URL) -> Bool {
        FileManager.default.fileExists(atPath: sidecarURL(for: clip, in: folder).path)
    }

    private func makeLargeTIFFData(width: Int, height: Int) -> Data {
        guard let bitmap = NSBitmapImageRep(
            bitmapDataPlanes: nil,
            pixelsWide: width,
            pixelsHigh: height,
            bitsPerSample: 8,
            samplesPerPixel: 4,
            hasAlpha: true,
            isPlanar: false,
            colorSpaceName: .deviceRGB,
            bytesPerRow: 0,
            bitsPerPixel: 0
        ) else {
            return TestFixtures.tiffData()
        }
        return bitmap.representation(using: .tiff, properties: [:]) ?? TestFixtures.tiffData()
    }

    private func makeNoisyPNGData(seed: UInt32, width: Int, height: Int) -> Data {
        var bytes = [UInt8](repeating: 255, count: width * height * 4)
        var state = seed &+ 1
        for offset in stride(from: 0, to: bytes.count, by: 4) {
            state = state &* 1_664_525 &+ 1_013_904_223
            bytes[offset] = UInt8((state >> 24) & 0xFF)
            bytes[offset + 1] = UInt8((state >> 16) & 0xFF)
            bytes[offset + 2] = UInt8((state >> 8) & 0xFF)
            bytes[offset + 3] = 255
        }
        guard let provider = CGDataProvider(data: Data(bytes) as CFData),
            let cgImage = CGImage(
                width: width,
                height: height,
                bitsPerComponent: 8,
                bitsPerPixel: 32,
                bytesPerRow: width * 4,
                space: CGColorSpaceCreateDeviceRGB(),
                bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
                provider: provider,
                decode: nil,
                shouldInterpolate: false,
                intent: .defaultIntent
            )
        else {
            return TestFixtures.pngData()
        }
        let output = NSMutableData()
        guard let destination = CGImageDestinationCreateWithData(
            output as CFMutableData,
            UTType.png.identifier as CFString,
            1,
            nil
        ) else {
            return TestFixtures.pngData()
        }
        CGImageDestinationAddImage(destination, cgImage, nil)
        guard CGImageDestinationFinalize(destination) else {
            return TestFixtures.pngData()
        }
        return output as Data
    }

    private func currentPhysicalFootprintBytes() -> UInt64? {
        Self.readPhysicalFootprintBytes()
    }

    nonisolated private static func readPhysicalFootprintBytes() -> UInt64? {
        var info = task_vm_info_data_t()
        var count = mach_msg_type_number_t(
            MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<integer_t>.size
        )
        let result = withUnsafeMutablePointer(to: &info) { pointer in
            pointer.withMemoryRebound(to: integer_t.self, capacity: Int(count)) { intPtr in
                task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), intPtr, &count)
            }
        }
        guard result == KERN_SUCCESS else { return nil }
        return info.phys_footprint
    }
}
