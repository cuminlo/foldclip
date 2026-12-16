import AppKit
import Foundation
import Testing
import FoldclipCoreBridge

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
        try model.assignShortcut(custom, to: .toggleRecording)
        #expect(model.shortcut(for: .toggleRecording) == custom)
        #expect(fixture.preferences.preferences.hotkeys.toggleRecording == custom)
        #expect(model.shortcutConflict == nil)
        #expect(notified == 1)

        // A fresh store instance sees the persisted binding.
        let reloaded = LocalPreferencesStore(defaults: fixture.defaults)
        #expect(reloaded.preferences.hotkeys.toggleRecording == custom)

        model.clearShortcut(for: .clearHistory)
        #expect(model.shortcut(for: .clearHistory) == nil)
        #expect(fixture.preferences.preferences.hotkeys.clearHistory == nil)
        #expect(notified == 2)

        // Re-assigning the same combination to the same group is not a conflict.
        try model.assignShortcut(custom, to: .toggleRecording)
        #expect(notified == 3)

        model.restoreDefaultShortcuts()
        #expect(fixture.preferences.preferences.hotkeys == HotkeyBindings())
        #expect(model.shortcut(for: .clearHistory) == HotkeyBindings().clearHistory)
        #expect(notified == 4)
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

    @Test("Reconcile, cache rebuild, storage stats and ignore-template copy work from the Sync & Storage tab")
    func syncAndStorageActions() throws {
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

        let external = fixture.folderA.appendingPathComponent("history/2026-01-03/040506000_cafebabe.txt")
        try FileManager.default.createDirectory(at: external.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data("reconciled clip".utf8).write(to: external)
        try model.reconcileNow()
        #expect(model.lastError == nil)
        #expect(model.stats?.historyCount == 1)
        #expect(try store.search("reconciled").clips.count == 1)
        #expect(model.statusMessage != nil)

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
}
