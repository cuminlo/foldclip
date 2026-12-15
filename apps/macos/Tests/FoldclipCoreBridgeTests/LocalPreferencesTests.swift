import Foundation
import Testing
import FoldclipCoreBridge

@Suite("LocalPreferences")
struct LocalPreferencesTests {
    @Test("Defaults match the product spec")
    func defaults() {
        let prefs = LocalPreferences()
        #expect(prefs.schemaVersion == LocalPreferences.currentSchemaVersion)
        #expect(prefs.customSyncFolderPath == nil)
        #expect(prefs.hotkeys.openHistory == .openHistoryDefault)
        #expect(prefs.hotkeys.openSnippets == .openSnippetsDefault)
        #expect(prefs.hotkeys.toggleRecording == nil)
        #expect(prefs.hotkeys.clearHistory == nil)
        #expect(prefs.recordingPaused == false)
        #expect(prefs.panelPositionMode == .followCursor)
        #expect(prefs.autoPasteEnabled)
        #expect(prefs.promoteOnPaste)
        #expect(prefs.includeSnippetsInHistorySearch == false)
        #expect(prefs.plainNumberKeySelectionEnabled == false)
        #expect(prefs.theme == .system)
        #expect(prefs.respectSensitiveMarkers)
        #expect(prefs.recordSourceApplication)
        #expect(prefs.recordDeviceName)
        #expect(prefs.blockedBundleIdentifiers == LocalPreferences.builtInBlockedBundleIdentifiers)
    }

    @Test("Default hotkeys use Ctrl+Shift with V and B")
    func defaultHotkeys() {
        #expect(HotkeyShortcut.openHistoryDefault.keyCode == 0x09)
        #expect(HotkeyShortcut.openHistoryDefault.modifiers == [.control, .shift])
        #expect(HotkeyShortcut.openSnippetsDefault.keyCode == 0x0B)
        #expect(HotkeyShortcut.openSnippetsDefault.modifiers == [.control, .shift])
    }

    @Test("Built-in blocklist covers password managers and Keychain Access without duplicates")
    func builtInBlocklist() {
        let builtIn = LocalPreferences.builtInBlockedBundleIdentifiers
        for identifier in ["com.agilebits.onepassword", "com.bitwarden.desktop", "org.keepassxc.keepassxc", "com.apple.keychainaccess"] {
            #expect(builtIn.contains(identifier), "missing \(identifier)")
        }
        #expect(Set(builtIn).count == builtIn.count)
    }

    @Test("Round-trips every field through JSON")
    func roundTrip() throws {
        var prefs = LocalPreferences()
        prefs.customSyncFolderPath = "/Volumes/Sync/foldclip"
        prefs.hotkeys.openHistory = HotkeyShortcut(keyCode: 0x06, modifiers: [.command, .option])
        prefs.hotkeys.toggleRecording = HotkeyShortcut(keyCode: 0x11, modifiers: [.control, .option])
        prefs.recordingPaused = true
        prefs.panelPositionMode = .screenCenter
        prefs.autoPasteEnabled = false
        prefs.promoteOnPaste = false
        prefs.includeSnippetsInHistorySearch = true
        prefs.plainNumberKeySelectionEnabled = true
        prefs.theme = .dark
        prefs.respectSensitiveMarkers = false
        prefs.recordSourceApplication = false
        prefs.recordDeviceName = false
        prefs.blockedBundleIdentifiers.append("com.example.secret")

        let decoded = try JSONDecoder().decode(LocalPreferences.self, from: try prefs.encodedData())
        #expect(decoded == prefs)
    }

    @Test("Decoding tolerates missing, unknown and malformed keys")
    func tolerantDecoding() throws {
        let json = """
        {"schemaVersion": 1, "recordingPaused": "yes", "theme": "neon", "customSyncFolderPath": "   ", \
        "hotkeys": {"openHistory": 7}, "autoPasteEnabled": true, "blockedBundleIdentifiers": ["Com.Example.App"]}
        """
        let prefs = try JSONDecoder().decode(LocalPreferences.self, from: Data(json.utf8))

        #expect(prefs.recordingPaused == false)
        #expect(prefs.theme == .system)
        #expect(prefs.customSyncFolderPath == nil)
        #expect(prefs.hotkeys == HotkeyBindings())
        #expect(prefs.autoPasteEnabled)
        #expect(prefs.blockedBundleIdentifiers == ["Com.Example.App"])
    }

    @Test("Sync folder paths are normalized: trimmed, ~ expanded, trailing slash dropped, blank → nil")
    func normalizeSyncFolderPath() {
        let home = NSHomeDirectory()
        #expect(LocalPreferences.normalizeSyncFolderPath("  ~/Sync/  ") == "\(home)/Sync")
        #expect(LocalPreferences.normalizeSyncFolderPath("~") == home)
        #expect(LocalPreferences.normalizeSyncFolderPath("/Volumes/USB//") == "/Volumes/USB")
        #expect(LocalPreferences.normalizeSyncFolderPath("/") == "/")
        #expect(LocalPreferences.normalizeSyncFolderPath("") == nil)
        #expect(LocalPreferences.normalizeSyncFolderPath("  ") == nil)
        #expect(LocalPreferences.normalizeSyncFolderPath(nil) == nil)
    }

    @MainActor
    @Test("Store persists to an injected suite and reloads it")
    func storePersistsToInjectedSuite() {
        let suite = TestFixtures.makeUserDefaults()
        let defaults = suite.defaults
        defer { defaults.removePersistentDomain(forName: suite.suiteName) }

        let store = LocalPreferencesStore(defaults: defaults)
        #expect(store.preferences == LocalPreferences())
        store.update { prefs in
            prefs.theme = .dark
            prefs.recordingPaused = true
            prefs.hotkeys.clearHistory = HotkeyShortcut(keyCode: 0x08, modifiers: [.command, .shift])
        }
        store.setCustomSyncFolderPath("~/Sync/foldclip")

        let reloaded = LocalPreferencesStore(defaults: defaults)
        #expect(reloaded.preferences == store.preferences)
        #expect(reloaded.preferences.customSyncFolderPath == "\(NSHomeDirectory())/Sync/foldclip")
        #expect(reloaded.preferences.theme == .dark)

        reloaded.reset()
        #expect(reloaded.preferences == LocalPreferences())
        #expect(LocalPreferencesStore(defaults: suite.defaults).preferences == LocalPreferences())
    }

    @MainActor
    @Test("Corrupt stored JSON falls back to defaults")
    func corruptStoredJSONFallsBack() {
        let suite = TestFixtures.makeUserDefaults()
        suite.defaults.set(Data("not json".utf8), forKey: LocalPreferences.defaultsKey)
        #expect(LocalPreferencesStore(defaults: suite.defaults).preferences == LocalPreferences())
    }

    @MainActor
    @Test("Recording pause toggles and blocklist helpers behave")
    func pauseAndBlocklistHelpers() {
        let store = LocalPreferencesStore(defaults: TestFixtures.makeUserDefaults().defaults)
        store.toggleRecordingPaused()
        #expect(store.preferences.recordingPaused)
        store.setRecordingPaused(false)
        #expect(store.preferences.recordingPaused == false)

        store.addBlockedBundleIdentifier("com.example.secrets")
        #expect(store.isBlocked(bundleIdentifier: "COM.Example.Secrets"))
        #expect(store.isBlocked(bundleIdentifier: "com.apple.Safari") == false)
        store.removeBlockedBundleIdentifier("com.example.secrets")
        #expect(store.isBlocked(bundleIdentifier: "com.example.secrets") == false)
        #expect(store.preferences.blockedBundleIdentifiers.contains("com.agilebits.onepassword"))
    }
}
