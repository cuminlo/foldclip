import CoreGraphics
import Foundation
import Testing
import FoldclipCoreBridge

@Suite("LocalPreferences")
struct LocalPreferencesTests {
    @Test("Defaults match the product spec")
    func defaults() {
        let prefs = LocalPreferences()
        #expect(LocalPreferences.currentSchemaVersion == 2)
        #expect(prefs.schemaVersion == 2)
        #expect(prefs.schemaVersion == LocalPreferences.currentSchemaVersion)
        #expect(prefs.customSyncFolderPath == nil)
        #expect(prefs.hotkeys.openHistory == .openHistoryDefault)
        #expect(prefs.hotkeys.openSnippets == .openSnippetsDefault)
        #expect(prefs.hotkeys.sequentialPaste == nil)
        #expect(prefs.panelPositionMode == .followCursor)
        #expect(prefs.lastPanelOrigin == nil)
        #expect(PanelPositionMode.allCases.contains(.rememberLastPosition))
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

    @Test("Default hotkeys use Cmd+Shift with V and B")
    func defaultHotkeys() {
        #expect(HotkeyShortcut.openHistoryDefault.keyCode == 0x09)
        #expect(HotkeyShortcut.openHistoryDefault.modifiers == [.command, .shift])
        #expect(HotkeyShortcut.openSnippetsDefault.keyCode == 0x0B)
        #expect(HotkeyShortcut.openSnippetsDefault.modifiers == [.command, .shift])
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
        prefs.hotkeys.sequentialPaste = HotkeyShortcut(keyCode: 0x23, modifiers: [.command, .option, .shift])
        prefs.panelPositionMode = .rememberLastPosition
        prefs.lastPanelOrigin = PanelOrigin(x: 120.5, y: 340.25)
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

    @Test("Persisted hotkeys keep all three fields, including an unbound Sequential Paste as null")
    func persistsUnboundSequentialPaste() throws {
        let json = try #require(try JSONSerialization.jsonObject(with: try LocalPreferences().encodedData()) as? [String: Any])
        let hotkeys = try #require(json["hotkeys"] as? [String: Any])
        #expect(hotkeys["openHistory"] != nil)
        #expect(hotkeys["openSnippets"] != nil)
        #expect(hotkeys["sequentialPaste"] is NSNull)
    }

    @Test("Decoding tolerates missing, unknown and malformed keys")
    func tolerantDecoding() throws {
        let json = """
        {"schemaVersion": 1, "recordingPaused": "yes", "theme": "neon", "customSyncFolderPath": "   ", \
        "hotkeys": {"openHistory": 7}, "autoPasteEnabled": true, "blockedBundleIdentifiers": ["Com.Example.App"]}
        """
        let prefs = try JSONDecoder().decode(LocalPreferences.self, from: Data(json.utf8))

        #expect(prefs.theme == .system)
        #expect(prefs.customSyncFolderPath == nil)
        #expect(prefs.hotkeys == HotkeyBindings())
        #expect(prefs.autoPasteEnabled)
        #expect(prefs.blockedBundleIdentifiers == ["Com.Example.App"])
        #expect(prefs.lastPanelOrigin == nil)

        let badOriginJson = """
        {"schemaVersion": 2, "panelPositionMode": "rememberLastPosition", "lastPanelOrigin": {"x": "bad", "y": 100}}
        """
        let badOriginPrefs = try JSONDecoder().decode(LocalPreferences.self, from: Data(badOriginJson.utf8))
        #expect(badOriginPrefs.panelPositionMode == .rememberLastPosition)
        #expect(badOriginPrefs.lastPanelOrigin == nil)
    }

    @MainActor
    @Test("Legacy preferences JSON containing recordingPaused, toggleRecording and clearHistory decodes cleanly and preserves other settings")
    func decodesLegacyPausedAndToggleRecordingFields() throws {
        let customHistory = HotkeyShortcut(keyCode: 0x06, modifiers: [.command, .option])
        let customSnippets = HotkeyShortcut(keyCode: 0x0F, modifiers: [.control, .option])
        let legacyJson = """
        {
            "schemaVersion": 2,
            "customSyncFolderPath": "/Volumes/Sync/foldclip",
            "recordingPaused": true,
            "theme": "dark",
            "autoPasteEnabled": false,
            "blockedBundleIdentifiers": ["com.example.secret"],
            "hotkeys": {
                "openHistory": {"keyCode": 6, "modifiers": ["command", "option"]},
                "openSnippets": {"keyCode": 15, "modifiers": ["control", "option"]},
                "toggleRecording": {"keyCode": 17, "modifiers": ["command", "option"]},
                "clearHistory": {"keyCode": 8, "modifiers": ["command", "shift"]}
            }
        }
        """

        let decoded = try JSONDecoder().decode(LocalPreferences.self, from: Data(legacyJson.utf8))
        #expect(decoded.customSyncFolderPath == "/Volumes/Sync/foldclip")
        #expect(decoded.theme == .dark)
        #expect(decoded.autoPasteEnabled == false)
        #expect(decoded.blockedBundleIdentifiers == ["com.example.secret"])
        #expect(decoded.hotkeys.openHistory == customHistory)
        #expect(decoded.hotkeys.openSnippets == customSnippets)
        #expect(decoded.hotkeys.sequentialPaste == nil)

        let suite = TestFixtures.makeUserDefaults()
        let defaults = suite.defaults
        defer { defaults.removePersistentDomain(forName: suite.suiteName) }
        defaults.set(Data(legacyJson.utf8), forKey: LocalPreferences.defaultsKey)

        let store = LocalPreferencesStore(defaults: defaults)
        #expect(store.preferences == decoded)

        store.update { $0.promoteOnPaste = false }
        let persistedData = try #require(defaults.data(forKey: LocalPreferences.defaultsKey))
        let persistedJSON = try #require(try JSONSerialization.jsonObject(with: persistedData) as? [String: Any])
        #expect(persistedJSON["recordingPaused"] == nil)
        let persistedHotkeys = try #require(persistedJSON["hotkeys"] as? [String: Any])
        #expect(persistedHotkeys["toggleRecording"] == nil)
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
        }
        store.setCustomSyncFolderPath("~/Sync/foldclip")
        store.setPanelPositionMode(.rememberLastPosition)
        store.setLastPanelOrigin(PanelOrigin(CGPoint(x: 420, y: 260)))

        let reloaded = LocalPreferencesStore(defaults: defaults)
        #expect(reloaded.preferences == store.preferences)
        #expect(reloaded.preferences.customSyncFolderPath == "\(NSHomeDirectory())/Sync/foldclip")
        #expect(reloaded.preferences.theme == .dark)
        #expect(reloaded.preferences.panelPositionMode == .rememberLastPosition)
        #expect(reloaded.preferences.lastPanelOrigin == PanelOrigin(x: 420, y: 260))
        #expect(reloaded.preferences.lastPanelOrigin?.cgPoint == CGPoint(x: 420, y: 260))

        // Non-finite coordinates must be ignored.
        reloaded.setLastPanelOrigin(PanelOrigin(x: .nan, y: 100))
        #expect(reloaded.preferences.lastPanelOrigin == PanelOrigin(x: 420, y: 260))

        reloaded.reset()
        #expect(reloaded.preferences == LocalPreferences())
        #expect(reloaded.preferences.panelPositionMode == .followCursor)
        #expect(reloaded.preferences.lastPanelOrigin == nil)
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
    @Test("Blocklist helpers behave")
    func blocklistHelpers() {
        let store = LocalPreferencesStore(defaults: TestFixtures.makeUserDefaults().defaults)

        store.addBlockedBundleIdentifier("com.example.secrets")
        #expect(store.isBlocked(bundleIdentifier: "COM.Example.Secrets"))
        #expect(store.isBlocked(bundleIdentifier: "com.apple.Safari") == false)
        store.removeBlockedBundleIdentifier("com.example.secrets")
        #expect(store.isBlocked(bundleIdentifier: "com.example.secrets") == false)
        #expect(store.preferences.blockedBundleIdentifiers.contains("com.agilebits.onepassword"))
    }

    @Test("Schema v1 default hotkeys migrate to Cmd+Shift+V and Cmd+Shift+B")
    func migratesV1DefaultHotkeys() throws {
        let json = """
        {
            "schemaVersion": 1,
            "hotkeys": {
                "openHistory": {"keyCode": 9, "modifiers": ["control", "shift"]},
                "openSnippets": {"keyCode": 11, "modifiers": ["control", "shift"]}
            }
        }
        """

        let prefs = try JSONDecoder().decode(LocalPreferences.self, from: Data(json.utf8))
        #expect(prefs.schemaVersion == 2)
        #expect(prefs.hotkeys.openHistory == .openHistoryDefault)
        #expect(prefs.hotkeys.openSnippets == .openSnippetsDefault)
    }

    @Test("Schema v1 custom hotkeys including swapped legacy bindings are preserved")
    func preservesV1CustomHotkeys() throws {
        let swappedHistory = HotkeyShortcut(keyCode: 0x0B, modifiers: [.control, .shift])
        let swappedSnippets = HotkeyShortcut(keyCode: 0x09, modifiers: [.control, .shift])

        let json = """
        {
            "schemaVersion": 1,
            "hotkeys": {
                "openHistory": {"keyCode": 11, "modifiers": ["control", "shift"]},
                "openSnippets": {"keyCode": 9, "modifiers": ["control", "shift"]},
                "toggleRecording": {"keyCode": 17, "modifiers": ["command", "option"]},
                "clearHistory": {"keyCode": 8, "modifiers": ["command", "shift"]}
            }
        }
        """

        let prefs = try JSONDecoder().decode(LocalPreferences.self, from: Data(json.utf8))
        #expect(prefs.schemaVersion == 2)
        #expect(prefs.hotkeys.openHistory == swappedHistory)
        #expect(prefs.hotkeys.openSnippets == swappedSnippets)
    }

    @Test("Schema v1 cleared nil bindings stay nil while remaining legacy default migrates")
    func preservesV1ClearedBindings() throws {
        let explicitNullJson = """
        {
            "schemaVersion": 1,
            "hotkeys": {
                "openHistory": null,
                "openSnippets": {"keyCode": 11, "modifiers": ["control", "shift"]}
            }
        }
        """
        let explicitNullPrefs = try JSONDecoder().decode(LocalPreferences.self, from: Data(explicitNullJson.utf8))
        #expect(explicitNullPrefs.schemaVersion == 2)
        #expect(explicitNullPrefs.hotkeys.openHistory == nil)
        #expect(explicitNullPrefs.hotkeys.openSnippets == .openSnippetsDefault)

        let omittedKeyJson = """
        {
            "schemaVersion": 1,
            "hotkeys": {
                "openHistory": {"keyCode": 9, "modifiers": ["control", "shift"]}
            }
        }
        """
        let omittedKeyPrefs = try JSONDecoder().decode(LocalPreferences.self, from: Data(omittedKeyJson.utf8))
        #expect(omittedKeyPrefs.schemaVersion == 2)
        #expect(omittedKeyPrefs.hotkeys.openHistory == .openHistoryDefault)
        #expect(omittedKeyPrefs.hotkeys.openSnippets == nil)
    }

    @Test("Schema v2 and newer do not migrate legacy Ctrl+Shift+V/B combinations")
    func doesNotMigrateV2OrNewer() throws {
        let legacyHistory = HotkeyShortcut(keyCode: 0x09, modifiers: [.control, .shift])
        let legacySnippets = HotkeyShortcut(keyCode: 0x0B, modifiers: [.control, .shift])

        for version in [2, 3] {
            let json = """
            {
                "schemaVersion": \(version),
                "hotkeys": {
                    "openHistory": {"keyCode": 9, "modifiers": ["control", "shift"]},
                    "openSnippets": {"keyCode": 11, "modifiers": ["control", "shift"]}
                }
            }
            """
            let prefs = try JSONDecoder().decode(LocalPreferences.self, from: Data(json.utf8))
            #expect(prefs.schemaVersion == version)
            #expect(prefs.hotkeys.openHistory == legacyHistory)
            #expect(prefs.hotkeys.openSnippets == legacySnippets)
        }
    }

    @MainActor
    @Test("Store persists one-time v1 migration, respects later user change to Ctrl+Shift+V, and reset uses Cmd+Shift")
    func storePersistsOneTimeMigrationAndReset() throws {
        let suite = TestFixtures.makeUserDefaults()
        let defaults = suite.defaults
        defer { defaults.removePersistentDomain(forName: suite.suiteName) }

        let v1Json = """
        {
            "schemaVersion": 1,
            "hotkeys": {
                "openHistory": {"keyCode": 9, "modifiers": ["control", "shift"]},
                "openSnippets": {"keyCode": 11, "modifiers": ["control", "shift"]}
            }
        }
        """
        defaults.set(Data(v1Json.utf8), forKey: LocalPreferences.defaultsKey)

        let store = LocalPreferencesStore(defaults: defaults)
        #expect(store.preferences.schemaVersion == 2)
        #expect(store.preferences.hotkeys.openHistory == .openHistoryDefault)
        #expect(store.preferences.hotkeys.openSnippets == .openSnippetsDefault)

        let persistedData = try #require(defaults.data(forKey: LocalPreferences.defaultsKey))
        let persistedJSON = try #require(try JSONSerialization.jsonObject(with: persistedData) as? [String: Any])
        #expect(persistedJSON["schemaVersion"] as? Int == 2)

        let legacyHistory = HotkeyShortcut(keyCode: 0x09, modifiers: [.control, .shift])
        store.update { $0.hotkeys.openHistory = legacyHistory }

        let reloaded = LocalPreferencesStore(defaults: defaults)
        #expect(reloaded.preferences.schemaVersion == 2)
        #expect(reloaded.preferences.hotkeys.openHistory == legacyHistory)

        reloaded.reset()
        #expect(reloaded.preferences.schemaVersion == 2)
        #expect(reloaded.preferences.hotkeys.openHistory == .openHistoryDefault)
        #expect(reloaded.preferences.hotkeys.openSnippets == .openSnippetsDefault)
    }
}
