import AppKit
import Carbon
import Carbon.HIToolbox
import Foundation
import Observation

/// Actions that can be bound to a global hotkey. Raw values double as the Carbon hotkey id.
public enum HotkeyAction: Int, CaseIterable, Hashable, Sendable {
    case openHistory = 1
    case openSnippets = 2
    /// Sequential Paste; unbound by default.
    case sequentialPaste = 3

    /// Title shown in Preferences and, for panel actions, in the status bar menu.
    public var title: String {
        switch self {
        case .openHistory: return "打开剪贴板历史"
        case .openSnippets: return "打开片段列表"
        case .sequentialPaste: return "依次粘贴"
        }
    }
}

public enum HotkeyRegistrationError: Error, Equatable, Sendable {
    /// The Carbon event handler could not be installed (`status` is the `OSStatus`).
    case handlerInstallFailed(status: Int)
    /// The system rejected a combination (`status` is the `OSStatus`).
    case registrationFailed(action: HotkeyAction, status: Int)
}

// MARK: - Modifier conversion

public extension HotkeyModifier {
    /// Carbon `Modifiers` bit.
    var carbonMask: Int {
        switch self {
        case .command: return Int(cmdKey)
        case .option: return Int(optionKey)
        case .control: return Int(controlKey)
        case .shift: return Int(shiftKey)
        }
    }

    init?(carbonMask: Int) {
        guard let modifier = HotkeyModifier.allCases.first(where: { carbonMask & $0.carbonMask != 0 }) else {
            return nil
        }
        self = modifier
    }
}

public extension Set where Element == HotkeyModifier {
    /// Carbon `Modifiers` mask (`cmdKey`, `optionKey`, `controlKey`, `shiftKey`).
    var carbonModifiers: Int {
        reduce(0) { $0 | $1.carbonMask }
    }

    init(carbonModifiers: Int) {
        self.init()
        for modifier in HotkeyModifier.allCases where carbonModifiers & modifier.carbonMask != 0 {
            insert(modifier)
        }
    }

    /// `NSEvent.ModifierFlags` matching `keyEquivalentModifierMask` of `NSMenuItem`.
    var keyEquivalentModifierMask: NSEvent.ModifierFlags {
        var flags: NSEvent.ModifierFlags = []
        if contains(.command) { flags.insert(.command) }
        if contains(.option) { flags.insert(.option) }
        if contains(.control) { flags.insert(.control) }
        if contains(.shift) { flags.insert(.shift) }
        return flags
    }

    init(keyEquivalentModifierMask: NSEvent.ModifierFlags) {
        self.init()
        let flags = keyEquivalentModifierMask.intersection(.deviceIndependentFlagsMask)
        if flags.contains(.command) { insert(.command) }
        if flags.contains(.option) { insert(.option) }
        if flags.contains(.control) { insert(.control) }
        if flags.contains(.shift) { insert(.shift) }
    }
}

/// Display names of macOS virtual key codes (`kVK_ANSI_*`).
public enum VirtualKeyName {
    private static let names: [UInt32: String] = [
        0x00: "A", 0x01: "S", 0x02: "D", 0x03: "F", 0x04: "H", 0x05: "G", 0x06: "Z", 0x07: "X",
        0x08: "C", 0x09: "V", 0x0B: "B", 0x0C: "Q", 0x0D: "W", 0x0E: "E", 0x0F: "R", 0x10: "Y",
        0x11: "T", 0x12: "1", 0x13: "2", 0x14: "3", 0x15: "4", 0x16: "6", 0x17: "5", 0x18: "=",
        0x19: "9", 0x1A: "7", 0x1B: "-", 0x1C: "8", 0x1D: "0", 0x1E: "]", 0x1F: "O", 0x20: "U",
        0x21: "[", 0x22: "I", 0x23: "P", 0x24: "Return", 0x25: "L", 0x26: "J", 0x27: "'", 0x28: "K",
        0x29: ";", 0x2A: "\\", 0x2B: ",", 0x2C: "/", 0x2D: "N", 0x2E: "M", 0x2F: ".",
        0x30: "Tab", 0x31: "Space", 0x32: "`", 0x33: "⌫", 0x34: "Enter", 0x35: "Esc",
        0x41: "Keypad .", 0x43: "Keypad *", 0x45: "Keypad +", 0x4B: "Keypad /", 0x4C: "Keypad Enter",
        0x4E: "Keypad -", 0x51: "Keypad =", 0x52: "Keypad 0", 0x53: "Keypad 1", 0x54: "Keypad 2",
        0x55: "Keypad 3", 0x56: "Keypad 4", 0x57: "Keypad 5", 0x58: "Keypad 6", 0x59: "Keypad 7",
        0x5B: "Keypad 8", 0x5C: "Keypad 9",
        0x60: "F5", 0x61: "F6", 0x62: "F7", 0x63: "F3", 0x64: "F8", 0x65: "F9", 0x67: "F11",
        0x69: "F13", 0x6A: "F16", 0x6B: "F14", 0x6D: "F10", 0x6F: "F12", 0x71: "F15",
        0x72: "Help", 0x73: "Home", 0x74: "Page Up", 0x75: "⌦", 0x76: "F4", 0x77: "End",
        0x78: "F2", 0x79: "Page Down", 0x7A: "F1", 0x7B: "←", 0x7C: "→", 0x7D: "↓", 0x7E: "↑",
    ]

    /// Display name; `"#<code>"` for codes outside the table.
    public static func name(keyCode: UInt32) -> String {
        names[keyCode] ?? "#\(keyCode)"
    }

    /// `NSMenuItem.keyEquivalent` for a key code (`"\r"` for Return, `NSF1FunctionKey`… for F-keys).
    public static func keyEquivalent(keyCode: UInt32) -> String {
        switch keyCode {
        case 0x24: return "\r"
        case 0x30: return "\t"
        case 0x31: return " "
        case 0x33: return "\u{8}"
        case 0x34: return "\u{3}"
        case 0x35: return "\u{1b}"
        case 0x75: return "\u{7f}"
        case 0x7B: return String(UnicodeScalar(NSLeftArrowFunctionKey)!)
        case 0x7C: return String(UnicodeScalar(NSRightArrowFunctionKey)!)
        case 0x7D: return String(UnicodeScalar(NSDownArrowFunctionKey)!)
        case 0x7E: return String(UnicodeScalar(NSUpArrowFunctionKey)!)
        case 0x60...0x7A where isFunctionKey(keyCode): return functionKeyEquivalent(keyCode)
        default:
            let name = names[keyCode] ?? ""
            return name.count == 1 ? name.lowercased() : ""
        }
    }

    private static func isFunctionKey(_ keyCode: UInt32) -> Bool {
        functionKeyNumbers[keyCode] != nil
    }

    private static let functionKeyNumbers: [UInt32: Int] = [
        0x7A: 1, 0x78: 2, 0x63: 3, 0x76: 4, 0x60: 5, 0x61: 6, 0x62: 7, 0x64: 8, 0x65: 9,
        0x6D: 10, 0x67: 11, 0x6F: 12, 0x69: 13, 0x6B: 14, 0x71: 15, 0x6A: 16,
    ]

    private static func functionKeyEquivalent(_ keyCode: UInt32) -> String {
        let number = functionKeyNumbers[keyCode] ?? 0
        return String(UnicodeScalar(NSF1FunctionKey - 1 + number)!)
    }
}

public extension HotkeyShortcut {
    var carbonModifiers: Int {
        modifiers.carbonModifiers
    }

    /// `"⇧⌘V"`-style description.
    var displayString: String {
        var text = ""
        if modifiers.contains(.control) { text += "⌃" }
        if modifiers.contains(.option) { text += "⌥" }
        if modifiers.contains(.shift) { text += "⇧" }
        if modifiers.contains(.command) { text += "⌘" }
        return text + VirtualKeyName.name(keyCode: keyCode)
    }

    /// Character for `NSMenuItem.keyEquivalent`; `nil` when the key has no character.
    var keyEquivalent: String? {
        let equivalent = VirtualKeyName.keyEquivalent(keyCode: keyCode)
        return equivalent.isEmpty ? nil : equivalent
    }

    var keyEquivalentModifierMask: NSEvent.ModifierFlags {
        modifiers.keyEquivalentModifierMask
    }

    /// Shortcut pressed in `event` (for recording a new binding). `nil` without a
    /// non-shift modifier, since a bare key must keep working in every application.
    init?(keyEvent: NSEvent) {
        let flags = keyEvent.modifierFlags.intersection(.deviceIndependentFlagsMask)
        var modifiers = Set<HotkeyModifier>(keyEquivalentModifierMask: flags)
        modifiers.remove(.shift)
        guard !modifiers.isEmpty else { return nil }
        if flags.contains(.shift) { modifiers.insert(.shift) }
        self.init(keyCode: UInt32(keyEvent.keyCode), modifiers: modifiers)
    }
}

public extension HotkeyBindings {
    /// Bindings in menu order (`nil` marks a disabled shortcut).
    var orderedBindings: [(action: HotkeyAction, shortcut: HotkeyShortcut?)] {
        [
            (.openHistory, openHistory),
            (.openSnippets, openSnippets),
            (.sequentialPaste, sequentialPaste),
        ]
    }

    func shortcut(for action: HotkeyAction) -> HotkeyShortcut? {
        switch action {
        case .openHistory: return openHistory
        case .openSnippets: return openSnippets
        case .sequentialPaste: return sequentialPaste
        }
    }

    mutating func setShortcut(_ shortcut: HotkeyShortcut?, for action: HotkeyAction) {
        switch action {
        case .openHistory: openHistory = shortcut
        case .openSnippets: openSnippets = shortcut
        case .sequentialPaste: sequentialPaste = shortcut
        }
    }
}

// MARK: - Registrar

/// System hotkey registration, isolated behind a protocol so the manager's logic is testable.
public protocol HotKeyRegistering: AnyObject {
    /// Installs the Carbon event handler; `handler` runs on the main actor.
    /// Throws `HotkeyRegistrationError.handlerInstallFailed`.
    func installHandler(_ handler: @escaping @MainActor (HotkeyAction) -> Void) throws
    /// Registers `action`; returns the `OSStatus` (`noErr` == 0 on success).
    @discardableResult
    func register(action: HotkeyAction, keyCode: UInt32, modifiers: Int) -> Int
    func unregister(action: HotkeyAction)
    /// Removes the handler and every hotkey. The registrar is reusable afterwards.
    func shutdown()
}

/// `RegisterEventHotKey` / `InstallEventHandler` wrapper.
public final class CarbonHotKeyRegistrar: HotKeyRegistering, @unchecked Sendable {
    /// `'FCLP'` — separates our hotkeys from other libraries' in the same process.
    static let signature: OSType = 0x4643_4C50
    /// Status returned when `register` runs before `installHandler`.
    static let handlerMissingStatus = -9898

    private let lock = NSLock()
    private var handler: (@MainActor (HotkeyAction) -> Void)?
    private var eventHandler: EventHandlerRef?
    private var hotKeys: [HotkeyAction: EventHotKeyRef] = [:]

    public init() {}

    deinit {
        if let eventHandler {
            RemoveEventHandler(eventHandler)
        }
        for ref in hotKeys.values {
            UnregisterEventHotKey(ref)
        }
    }

    public func installHandler(_ handler: @escaping @MainActor (HotkeyAction) -> Void) throws {
        lock.lock()
        defer { lock.unlock() }
        if eventHandler == nil {
            var type = EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
            let status = InstallEventHandler(
                GetApplicationEventTarget(),
                { _, event, userData in
                    guard let event, let userData else { return OSStatus(eventNotHandledErr) }
                    var id = EventHotKeyID()
                    let status = GetEventParameter(
                        event,
                        EventParamName(kEventParamDirectObject),
                        EventParamType(typeEventHotKeyID),
                        nil,
                        MemoryLayout<EventHotKeyID>.size,
                        nil,
                        &id
                    )
                    guard status == noErr else { return status }
                    CarbonHotKeyRegistrar.fire(signature: id.signature, rawAction: id.id, userData: userData)
                    return noErr
                },
                1,
                &type,
                Unmanaged.passUnretained(self).toOpaque(),
                &eventHandler
            )
            guard status == noErr else {
                throw HotkeyRegistrationError.handlerInstallFailed(status: Int(status))
            }
        }
        self.handler = handler
    }

    /// Carbon calls this synchronously on the main thread.
    private static func fire(signature: OSType, rawAction: UInt32, userData: UnsafeMutableRawPointer) {
        guard signature == self.signature, let action = HotkeyAction(rawValue: Int(rawAction)) else { return }
        let registrar = Unmanaged<CarbonHotKeyRegistrar>.fromOpaque(userData).takeUnretainedValue()
        registrar.lock.lock()
        let handler = registrar.handler
        registrar.lock.unlock()
        MainActor.assumeIsolated {
            handler?(action)
        }
    }

    @discardableResult
    public func register(action: HotkeyAction, keyCode: UInt32, modifiers: Int) -> Int {
        lock.lock()
        defer { lock.unlock() }
        guard eventHandler != nil else { return Self.handlerMissingStatus }
        unregisterLocked(action)
        let id = EventHotKeyID(signature: Self.signature, id: UInt32(action.rawValue))
        var ref: EventHotKeyRef?
        let status = RegisterEventHotKey(keyCode, UInt32(modifiers), id, GetApplicationEventTarget(), 0, &ref)
        guard status == noErr, let ref else { return Int(status) }
        hotKeys[action] = ref
        return 0
    }

    public func unregister(action: HotkeyAction) {
        lock.lock()
        defer { lock.unlock() }
        unregisterLocked(action)
    }

    private func unregisterLocked(_ action: HotkeyAction) {
        guard let ref = hotKeys.removeValue(forKey: action) else { return }
        UnregisterEventHotKey(ref)
    }

    public func shutdown() {
        lock.lock()
        defer { lock.unlock() }
        if let eventHandler {
            RemoveEventHandler(eventHandler)
            self.eventHandler = nil
        }
        for action in hotKeys.keys {
            unregisterLocked(action)
        }
        handler = nil
    }
}

// MARK: - Manager

/// Keeps the Carbon registrations in sync with `LocalPreferences.hotkeys`.
///
/// Changing a binding (settings window, `#21`) re-registers immediately through Observation.
/// Two actions bound to the same combination: the first in `orderedBindings` wins.
@MainActor
@Observable
public final class GlobalHotKeyManager {
    public static let duplicateIgnoredStatus = -1

    public let preferences: LocalPreferencesStore
    /// Actions whose shortcut is currently registered with the system.
    public private(set) var registeredActions: Set<HotkeyAction> = []
    /// Actions whose registration failed, with the Carbon status (or `duplicateIgnoredStatus`).
    public private(set) var registrationErrors: [HotkeyAction: Int] = [:]
    public private(set) var isStarted = false
    public private(set) var isPaused = false
    public private(set) var lastError: String?

    @ObservationIgnored private let registrar: any HotKeyRegistering
    @ObservationIgnored private let handler: @MainActor (HotkeyAction) -> Void

    public init(
        preferences: LocalPreferencesStore,
        registrar: any HotKeyRegistering = CarbonHotKeyRegistrar(),
        handler: @escaping @MainActor (HotkeyAction) -> Void
    ) {
        self.preferences = preferences
        self.registrar = registrar
        self.handler = handler
    }

    /// Installs the Carbon handler and registers the current bindings. Idempotent.
    public func start() {
        guard !isStarted else { return }
        do {
            try registrar.installHandler { [weak self] action in
                guard let self, self.isStarted else { return }
                self.handler(action)
            }
        } catch HotkeyRegistrationError.handlerInstallFailed(let status) {
            lastError = "全局快捷键处理器注册失败（\(status)）。"
            return
        } catch {
            lastError = error.localizedDescription
            return
        }
        isStarted = true
        lastError = nil
        refresh()
        observeBindings()
    }

    /// Unregisters every hotkey and removes the handler. Idempotent.
    public func stop() {
        isPaused = false
        guard isStarted else { return }
        isStarted = false
        registrar.shutdown()
        registeredActions = []
        registrationErrors = [:]
    }

    /// Temporarily unregisters all hotkeys while recording a shortcut so pressing an existing
    /// combination reaches the local recorder instead of firing the global hotkey.
    public func setPaused(_ paused: Bool) {
        guard isPaused != paused else { return }
        isPaused = paused
        guard isStarted else { return }
        if paused {
            for action in HotkeyAction.allCases {
                registrar.unregister(action: action)
            }
            registeredActions = []
        } else {
            refresh()
        }
    }

    /// Re-reads the bindings and re-registers them (also used after a settings change).
    public func refresh() {
        guard isStarted, !isPaused else { return }
        for action in HotkeyAction.allCases {
            registrar.unregister(action: action)
        }
        registeredActions = []
        registrationErrors = [:]

        var claimed: Set<HotkeyShortcut> = []
        for (action, shortcut) in preferences.preferences.hotkeys.orderedBindings {
            guard let shortcut else { continue }
            guard !claimed.contains(shortcut) else {
                registrationErrors[action] = Self.duplicateIgnoredStatus
                continue
            }
            claimed.insert(shortcut)
            let status = registrar.register(action: action, keyCode: shortcut.keyCode, modifiers: shortcut.carbonModifiers)
            if status == 0 {
                registeredActions.insert(action)
            } else {
                registrationErrors[action] = status
            }
        }
    }

    public func shortcut(for action: HotkeyAction) -> HotkeyShortcut? {
        preferences.preferences.hotkeys.shortcut(for: action)
    }

    private func observeBindings() {
        withObservationTracking {
            _ = preferences.preferences.hotkeys
        } onChange: { [weak self] in
            Task { @MainActor in
                guard let self, self.isStarted else { return }
                self.refresh()
                self.observeBindings()
            }
        }
    }
}
