import CoreGraphics
import Foundation
import Observation

/// Appearance of Foldclip windows and panels.
public enum Theme: String, Codable, CaseIterable, Hashable, Sendable {
    case system
    case light
    case dark
}

/// Where the history panel is placed on screen by default.
public enum PanelPositionMode: String, Codable, CaseIterable, Hashable, Sendable {
    case followCursor
    case screenCenter
    case belowMenuBar
    case rememberLastPosition

    public var title: String {
        switch self {
        case .followCursor: "跟随光标"
        case .screenCenter: "屏幕居中"
        case .belowMenuBar: "菜单栏下方"
        case .rememberLastPosition: "记住上次位置"
        }
    }
}

/// Persisted AppKit screen origin of the floating panel (device-local only).
public struct PanelOrigin: Codable, Equatable, Hashable, Sendable {
    public var x: Double
    public var y: Double

    public init(x: Double, y: Double) {
        self.x = x
        self.y = y
    }

    public init(_ point: CGPoint) {
        self.x = Double(point.x)
        self.y = Double(point.y)
    }

    public var cgPoint: CGPoint {
        CGPoint(x: x, y: y)
    }

    var isFinite: Bool {
        x.isFinite && y.isFinite
    }
}

/// Modifier keys of a global hotkey.
public enum HotkeyModifier: String, Codable, CaseIterable, Hashable, Sendable {
    case command
    case option
    case control
    case shift
}

/// A global hotkey: a Carbon virtual key code (`kVK_ANSI_*`) plus modifiers.
public struct HotkeyShortcut: Codable, Equatable, Hashable, Sendable {
    public var keyCode: UInt32
    public var modifiers: Set<HotkeyModifier>

    public init(keyCode: UInt32, modifiers: Set<HotkeyModifier>) {
        self.keyCode = keyCode
        self.modifiers = modifiers
    }

    /// Cmd+Shift+V — opens the history panel.
    public static let openHistoryDefault = HotkeyShortcut(keyCode: 0x09, modifiers: [.command, .shift])
    /// Cmd+Shift+B — opens the Snippet panel.
    public static let openSnippetsDefault = HotkeyShortcut(keyCode: 0x0B, modifiers: [.command, .shift])
}

/// The global hotkey groups. A `nil` binding disables that shortcut.
public struct HotkeyBindings: Codable, Equatable, Hashable, Sendable {
    public var openHistory: HotkeyShortcut?
    public var openSnippets: HotkeyShortcut?
    /// Sequential Paste; unbound by default.
    public var sequentialPaste: HotkeyShortcut?

    public init(
        openHistory: HotkeyShortcut? = HotkeyShortcut.openHistoryDefault,
        openSnippets: HotkeyShortcut? = HotkeyShortcut.openSnippetsDefault,
        sequentialPaste: HotkeyShortcut? = nil
    ) {
        self.openHistory = openHistory
        self.openSnippets = openSnippets
        self.sequentialPaste = sequentialPaste
    }

    private enum CodingKeys: String, CodingKey {
        case openHistory, openSnippets, sequentialPaste
    }

    /// Writes every binding, including unbound ones as `null`, so the persisted document always
    /// carries the full schema; older documents without the keys still decode as `nil`.
    public func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(openHistory, forKey: .openHistory)
        try container.encode(openSnippets, forKey: .openSnippets)
        try container.encode(sequentialPaste, forKey: .sequentialPaste)
    }
}

/// Device-local preferences of the macOS app.
///
/// Persisted as one JSON document in `UserDefaults` (never inside the Sync Folder). Decoding is
/// tolerant: fields that are missing, malformed, or from another schema version fall back to
/// their defaults so an older or newer document never prevents the app from launching.
public struct LocalPreferences: Codable, Equatable, Hashable, Sendable {
    /// Bump when a persisted field is renamed or changes meaning.
    public static let currentSchemaVersion = 3
    /// `UserDefaults` key that holds the JSON document.
    public static let defaultsKey = "localPreferences"

    private static let legacyV1OpenHistoryDefault = HotkeyShortcut(keyCode: 0x09, modifiers: [.control, .shift])
    private static let legacyV1OpenSnippetsDefault = HotkeyShortcut(keyCode: 0x0B, modifiers: [.control, .shift])
    private static let migrationFlagKey = CodingUserInfoKey(rawValue: "LocalPreferences.migrationFlag")!

    private final class MigrationFlag {
        var didMigrate = false
    }

    /// Password managers and keychain tools whose clipboard writes are never recorded.
    public static let builtInBlockedBundleIdentifiers: [String] = [
        "com.agilebits.onepassword",  // 1Password 7 and earlier
        "com.1password.1password",    // 1Password 8 and later
        "com.bitwarden.desktop",
        "org.keepassxc.keepassxc",
        "com.apple.keychainaccess",
        "com.apple.passwords",         // Passwords.app (macOS 15+)
    ]

    public var schemaVersion: Int = LocalPreferences.currentSchemaVersion
    /// Explicit Sync Folder path; `nil` lets the core resolve its default.
    public var customSyncFolderPath: String?
    public var hotkeys: HotkeyBindings = HotkeyBindings()
    public var panelPositionMode: PanelPositionMode = .followCursor
    public var lastPanelOrigin: PanelOrigin?
    /// Off by default; when enabled, confirming a Clip also sends ⌘V to the previously frontmost app.
    public var autoPasteEnabled: Bool = false
    /// Legacy v2 value awaiting one-time sync into `history.move_to_top_on_paste`.
    var legacyPromoteOnPaste: Bool?
    public var hasPendingPromoteOnPasteMigration: Bool {
        legacyPromoteOnPaste != nil
    }
    public var includeSnippetsInHistorySearch: Bool = false
    /// Select results with plain number keys while the search field is empty.
    public var plainNumberKeySelectionEnabled: Bool = false
    /// Show the shortcut hint bar at the bottom of the panel.
    public var showShortcutHints: Bool = true
    public var theme: Theme = .system
    /// Skip clipboard content carrying the system's secret/ephemeral markers.
    public var respectSensitiveMarkers: Bool = true
    public var blockedBundleIdentifiers: [String] = LocalPreferences.builtInBlockedBundleIdentifiers
    public var recordSourceApplication: Bool = true
    public var recordDeviceName: Bool = true
    /// Show the Snippet Manager editor in a monospace font.
    public var snippetEditorUsesMonospace: Bool = false

    public init() {}

    private enum CodingKeys: String, CodingKey {
        case schemaVersion, customSyncFolderPath, hotkeys, panelPositionMode, lastPanelOrigin
        case autoPasteEnabled, promoteOnPaste, includeSnippetsInHistorySearch, plainNumberKeySelectionEnabled
        case showShortcutHints
        case theme, respectSensitiveMarkers, blockedBundleIdentifiers, recordSourceApplication, recordDeviceName
        case snippetEditorUsesMonospace
    }

    public init(from decoder: Decoder) throws {
        let values = try decoder.container(keyedBy: CodingKeys.self)
        func value<T: Decodable>(_ key: CodingKeys) -> T? {
            (try? values.decodeIfPresent(T.self, forKey: key)).flatMap { $0 }
        }
        self.init()
        if let version: Int = value(.schemaVersion) {
            schemaVersion = version
        }
        let storedPromoteOnPaste: Bool? = value(.promoteOnPaste)
        customSyncFolderPath = Self.normalizeSyncFolderPath(value(.customSyncFolderPath) as String?)
        if let bindings: HotkeyBindings = value(.hotkeys) {
            hotkeys = bindings
        }
        if let mode: PanelPositionMode = value(.panelPositionMode) {
            panelPositionMode = mode
        }
        if let origin: PanelOrigin = value(.lastPanelOrigin), origin.isFinite {
            lastPanelOrigin = origin
        }
        if let enabled: Bool = value(.autoPasteEnabled) {
            autoPasteEnabled = enabled
        }
        if let include: Bool = value(.includeSnippetsInHistorySearch) {
            includeSnippetsInHistorySearch = include
        }
        if let numberKeys: Bool = value(.plainNumberKeySelectionEnabled) {
            plainNumberKeySelectionEnabled = numberKeys
        }
        if let hints: Bool = value(.showShortcutHints) {
            showShortcutHints = hints
        }
        if let preferred: Theme = value(.theme) {
            theme = preferred
        }
        if let respect: Bool = value(.respectSensitiveMarkers) {
            respectSensitiveMarkers = respect
        }
        if let blocked: [String] = value(.blockedBundleIdentifiers) {
            blockedBundleIdentifiers = blocked
        }
        if let recordApp: Bool = value(.recordSourceApplication) {
            recordSourceApplication = recordApp
        }
        if let recordDevice: Bool = value(.recordDeviceName) {
            recordDeviceName = recordDevice
        }
        if let monospace: Bool = value(.snippetEditorUsesMonospace) {
            snippetEditorUsesMonospace = monospace
        }

        if schemaVersion < Self.currentSchemaVersion {
            if schemaVersion < 2 {
                if hotkeys.openHistory == Self.legacyV1OpenHistoryDefault {
                    hotkeys.openHistory = .openHistoryDefault
                }
                if hotkeys.openSnippets == Self.legacyV1OpenSnippetsDefault {
                    hotkeys.openSnippets = .openSnippetsDefault
                }
            }
            if schemaVersion < 3, storedPromoteOnPaste == false {
                legacyPromoteOnPaste = false
                schemaVersion = 2
            } else {
                schemaVersion = Self.currentSchemaVersion
            }
            (decoder.userInfo[Self.migrationFlagKey] as? MigrationFlag)?.didMigrate = true
        }
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(schemaVersion, forKey: .schemaVersion)
        try container.encodeIfPresent(customSyncFolderPath, forKey: .customSyncFolderPath)
        try container.encode(hotkeys, forKey: .hotkeys)
        try container.encode(panelPositionMode, forKey: .panelPositionMode)
        try container.encodeIfPresent(lastPanelOrigin, forKey: .lastPanelOrigin)
        try container.encode(autoPasteEnabled, forKey: .autoPasteEnabled)
        try container.encodeIfPresent(legacyPromoteOnPaste, forKey: .promoteOnPaste)
        try container.encode(includeSnippetsInHistorySearch, forKey: .includeSnippetsInHistorySearch)
        try container.encode(plainNumberKeySelectionEnabled, forKey: .plainNumberKeySelectionEnabled)
        try container.encode(showShortcutHints, forKey: .showShortcutHints)
        try container.encode(theme, forKey: .theme)
        try container.encode(respectSensitiveMarkers, forKey: .respectSensitiveMarkers)
        try container.encode(blockedBundleIdentifiers, forKey: .blockedBundleIdentifiers)
        try container.encode(recordSourceApplication, forKey: .recordSourceApplication)
        try container.encode(recordDeviceName, forKey: .recordDeviceName)
        try container.encode(snippetEditorUsesMonospace, forKey: .snippetEditorUsesMonospace)
    }

    /// Trims whitespace, expands a leading `~`, drops trailing slashes, and maps blank input
    /// to `nil` so the core's default folder applies.
    public static func normalizeSyncFolderPath(_ path: String?) -> String? {
        guard var trimmed = path?.trimmingCharacters(in: .whitespacesAndNewlines), !trimmed.isEmpty else {
            return nil
        }
        if trimmed == "~" || trimmed.hasPrefix("~/") {
            let home = NSHomeDirectory()
            trimmed = trimmed == "~" ? home : home + String(trimmed.dropFirst(1))
        }
        while trimmed.count > 1 && trimmed.hasSuffix("/") {
            trimmed.removeLast()
        }
        return trimmed
    }

    public func encodedData() throws -> Data {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        return try encoder.encode(self)
    }

    public static func load(from defaults: UserDefaults = .standard) -> LocalPreferences {
        loadWithMigrationStatus(from: defaults).preferences
    }

    static func loadWithMigrationStatus(from defaults: UserDefaults = .standard) -> (preferences: LocalPreferences, didMigrate: Bool) {
        guard let data = defaults.data(forKey: defaultsKey) else {
            return (LocalPreferences(), false)
        }
        let decoder = JSONDecoder()
        let flag = MigrationFlag()
        decoder.userInfo[migrationFlagKey] = flag
        guard let decoded = try? decoder.decode(LocalPreferences.self, from: data) else {
            return (LocalPreferences(), false)
        }
        return (decoded, flag.didMigrate)
    }
}

/// Observable, persisted holder of `LocalPreferences`.
///
/// Injects an isolated `UserDefaults` suite (`UserDefaults(suiteName:)`) so tests never touch the
/// user's real preferences.
@MainActor
@Observable
public final class LocalPreferencesStore {
    private let defaults: UserDefaults
    public private(set) var preferences: LocalPreferences

    public init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        let (loaded, didMigrate) = LocalPreferences.loadWithMigrationStatus(from: defaults)
        self.preferences = loaded
        if didMigrate {
            persist()
        }
    }

    public func update(_ mutate: (inout LocalPreferences) -> Void) {
        var next = preferences
        mutate(&next)
        if !next.hasPendingPromoteOnPasteMigration {
            next.schemaVersion = LocalPreferences.currentSchemaVersion
        }
        preferences = next
        persist()
    }

    public func reset() {
        preferences = LocalPreferences()
        persist()
    }

    func completePromoteOnPasteMigration() {
        guard preferences.hasPendingPromoteOnPasteMigration else { return }
        preferences.legacyPromoteOnPaste = nil
        preferences.schemaVersion = LocalPreferences.currentSchemaVersion
        persist()
    }

    public func setCustomSyncFolderPath(_ path: String?) {
        update { $0.customSyncFolderPath = LocalPreferences.normalizeSyncFolderPath(path) }
    }

    public func setTheme(_ theme: Theme) {
        update { $0.theme = theme }
    }

    public func setPanelPositionMode(_ mode: PanelPositionMode) {
        update { $0.panelPositionMode = mode }
    }

    public func setLastPanelOrigin(_ origin: PanelOrigin?) {
        if let origin, !origin.isFinite {
            return
        }
        update { $0.lastPanelOrigin = origin }
    }

    public func setSnippetEditorUsesMonospace(_ enabled: Bool) {
        update { $0.snippetEditorUsesMonospace = enabled }
    }

    public func addBlockedBundleIdentifier(_ bundleIdentifier: String) {
        let trimmed = bundleIdentifier.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !isBlocked(bundleIdentifier: trimmed) else { return }
        update { $0.blockedBundleIdentifiers.append(trimmed) }
    }

    public func removeBlockedBundleIdentifier(_ bundleIdentifier: String) {
        update {
            $0.blockedBundleIdentifiers.removeAll {
                $0.caseInsensitiveCompare(bundleIdentifier) == .orderedSame
            }
        }
    }

    public func isBlocked(bundleIdentifier: String) -> Bool {
        preferences.blockedBundleIdentifiers.contains {
            $0.caseInsensitiveCompare(bundleIdentifier) == .orderedSame
        }
    }

    private func persist() {
        // JSONEncoder only fails on unsupported value types, which this struct cannot contain.
        defaults.set(try? preferences.encodedData(), forKey: LocalPreferences.defaultsKey)
    }
}
