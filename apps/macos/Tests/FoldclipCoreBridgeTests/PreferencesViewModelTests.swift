import AppKit
import CoreGraphics
import Foundation
import ImageIO
import SQLite3
import Testing
import UniformTypeIdentifiers
import FoldclipCoreBridge

private let maccySQLiteTransient = unsafeBitCast(-1, to: sqlite3_destructor_type.self)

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

        // Revert restores the applied values.
        model.updateField(.maxItems, "999")
        #expect(model.isConfigDirty)
        model.revertSharedConfig()
        #expect(!model.isConfigDirty)
        #expect(model.configForm[.maxItems] == "250")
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
        try model.assignShortcut(custom, to: .clearHistory)
        #expect(model.shortcut(for: .clearHistory) == custom)
        #expect(fixture.preferences.preferences.hotkeys.clearHistory == custom)
        #expect(model.shortcutConflict == nil)
        #expect(notified == 1)

        // A fresh store instance sees the persisted binding.
        let reloaded = LocalPreferencesStore(defaults: fixture.defaults)
        #expect(reloaded.preferences.hotkeys.clearHistory == custom)

        model.clearShortcut(for: .clearHistory)
        #expect(model.shortcut(for: .clearHistory) == nil)
        #expect(fixture.preferences.preferences.hotkeys.clearHistory == nil)
        #expect(notified == 2)

        // Re-assigning a combination to clearHistory notifies and keeps no conflict.
        try model.assignShortcut(custom, to: .clearHistory)
        try model.assignShortcut(custom, to: .clearHistory)
        #expect(notified == 4)

        model.restoreDefaultShortcuts()
        #expect(fixture.preferences.preferences.hotkeys == HotkeyBindings())
        #expect(model.shortcut(for: .clearHistory) == HotkeyBindings().clearHistory)
        #expect(notified == 5)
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
    func maccyDetectionVisibility() throws {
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
        #expect(throws: MaccyImportError.authorizationRequired) {
            try model.prepareMaccyImport()
        }
        #expect(model.importErrorMessage != nil)
        #expect(model.pendingMaccyImport == nil)
        #expect(throws: MaccyImportError.authorizationRequired) {
            try model.prepareMaccyImport(from: sandboxURL)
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
    func importMaccyStorageEndToEnd() throws {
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

        let preview = try model.prepareMaccyImport()
        #expect(preview.sourceURL == databaseURL)
        #expect(preview.totalEntries == 10)
        #expect(preview.pinnedEntries == 1)
        #expect(preview.historyEntries == 9)
        #expect(preview.maxHistoryItems == 1_000)
        #expect(preview.maxHistoryAgeDays == 90)
        #expect(model.pendingMaccyImport == preview)
        #expect(model.isImporting == false)
        let prompt = try #require(model.maccyImportPromptMessage)
        #expect(prompt.contains("待导入 10 条"))
        #expect(prompt.contains("历史 9 条"))
        #expect(prompt.contains("置顶 1 条"))
        #expect(prompt.contains("最多 1000 条"))
        #expect(prompt.contains("最多 90 天"))
        #expect(model.stats?.historyCount == 0)

        let report = try model.confirmMaccyImport()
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

        _ = try model.prepareMaccyImport(from: databaseURL)
        let secondReport = try model.confirmMaccyImport()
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
    func maccyImportErrorFeedback() throws {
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
        #expect(throws: MaccyImportError.databaseNotFound) {
            try model.prepareMaccyImport()
        }
        #expect(model.importErrorMessage != nil)
        #expect(model.pendingMaccyImport == nil)
        #expect(throws: MaccyImportError.noPendingImport) {
            try model.confirmMaccyImport()
        }

        let corruptURL = fixture.root.appendingPathComponent("corrupt/Storage.sqlite")
        try FileManager.default.createDirectory(
            at: corruptURL.deletingLastPathComponent(),
            withIntermediateDirectories: true
        )
        try Data("not a sqlite database".utf8).write(to: corruptURL)
        #expect(throws: MaccyImportError.self) {
            try model.prepareMaccyImport(from: corruptURL)
        }
        #expect(model.importErrorMessage != nil)
        #expect(model.pendingMaccyImport == nil)

        let validURL = fixture.root.appendingPathComponent("valid/Storage.sqlite")
        try makeMaccyDatabase(at: validURL, items: [], orphanContents: [], danglingContents: [])
        let preview = try model.prepareMaccyImport(from: validURL)
        #expect(preview.totalEntries == 0)
        #expect(preview.pinnedEntries == 0)
        #expect(preview.historyEntries == 0)
        #expect(model.pendingMaccyImport == preview)
        model.cancelMaccyImport()
        #expect(model.pendingMaccyImport == nil)
        #expect(throws: MaccyImportError.noPendingImport) {
            try model.confirmMaccyImport()
        }

        _ = try model.prepareMaccyImport(from: validURL)
        let emptyReport = try model.confirmMaccyImport()
        #expect(emptyReport.historyClipsImported == 0)
        #expect(emptyReport.pinnedClipsImported == 0)
        #expect(model.importSummaryMessage == "导入完成：未发现可导入的条目。")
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
                maccySQLiteTransient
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
                _ = sqlite3_bind_text(statement, index, pointer, -1, maccySQLiteTransient)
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
}
