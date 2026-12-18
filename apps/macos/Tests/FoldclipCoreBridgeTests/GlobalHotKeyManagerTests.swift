import AppKit
import Carbon
import Foundation
import Testing
import FoldclipCoreBridge

/// Records what the manager asks the system to do.
final class RecordingRegistrar: HotKeyRegistering {
    var installed = false
    var handler: (@MainActor (HotkeyAction) -> Void)?
    var registrations: [(action: HotkeyAction, keyCode: UInt32, modifiers: Int)] = []
    var unregistered: [HotkeyAction] = []
    var statusFor: [HotkeyAction: Int] = [:]
    var installStatus = 0
    var shutdownCount = 0

    func installHandler(_ handler: @escaping @MainActor (HotkeyAction) -> Void) throws {
        if installStatus != 0 {
            throw HotkeyRegistrationError.handlerInstallFailed(status: installStatus)
        }
        installed = true
        self.handler = handler
    }

    func register(action: HotkeyAction, keyCode: UInt32, modifiers: Int) -> Int {
        registrations.append((action, keyCode, modifiers))
        return statusFor[action] ?? 0
    }

    func unregister(action: HotkeyAction) {
        unregistered.append(action)
        registrations.removeAll { $0.action == action }
    }

    func shutdown() {
        shutdownCount += 1
        registrations = []
        installed = false
    }
}

@Suite("GlobalHotKeyManager")
struct GlobalHotKeyManagerTests {
    @MainActor
    private func makeManager(_ configure: ((inout LocalPreferences) -> Void)? = nil) -> (manager: GlobalHotKeyManager, registrar: RecordingRegistrar, suite: (defaults: UserDefaults, suiteName: String)) {
        let suite = TestFixtures.makeUserDefaults()
        let preferences = LocalPreferencesStore(defaults: suite.defaults)
        if let configure {
            preferences.update(configure)
        }
        let registrar = RecordingRegistrar()
        let manager = GlobalHotKeyManager(preferences: preferences, registrar: registrar) { _ in }
        return (manager, registrar, suite)
    }

    @MainActor
    @Test("start registers the default ⌘⇧V / ⌘⇧B shortcuts with Carbon modifiers; disabled shortcuts are skipped")
    func startRegistersDefaults() {
        let (manager, registrar, suite) = makeManager()
        defer { suite.defaults.removePersistentDomain(forName: suite.suiteName) }

        manager.start()

        #expect(manager.isStarted)
        #expect(registrar.installed)
        #expect(registrar.registrations.map(\.action) == [.openHistory, .openSnippets])
        #expect(registrar.registrations.map(\.keyCode) == [0x09, 0x0B])
        #expect(registrar.registrations.map(\.modifiers) == [Int(cmdKey | shiftKey), Int(cmdKey | shiftKey)])
        #expect(manager.registeredActions == [.openHistory, .openSnippets])
        #expect(manager.registrationErrors.isEmpty)
        #expect(manager.lastError == nil)
    }

    @MainActor
    @Test("start is idempotent and stop unregisters everything")
    func startStop() {
        let (manager, registrar, suite) = makeManager()
        defer { suite.defaults.removePersistentDomain(forName: suite.suiteName) }

        manager.start()
        manager.start()
        #expect(registrar.registrations.count == 2)

        manager.stop()
        #expect(!manager.isStarted)
        #expect(manager.registeredActions.isEmpty)
        #expect(registrar.shutdownCount == 1)
        #expect(!registrar.installed)

        manager.stop()
        #expect(registrar.shutdownCount == 1)
    }

    @MainActor
    @Test("Bindings added at runtime are registered on refresh; removed ones are unregistered")
    func dynamicReregistration() {
        let (manager, registrar, suite) = makeManager { prefs in prefs.hotkeys.openHistory = nil }
        defer { suite.defaults.removePersistentDomain(forName: suite.suiteName) }
        manager.start()

        manager.preferences.update { prefs in
            prefs.hotkeys.openHistory = HotkeyShortcut(keyCode: 0x23, modifiers: [.command, .option, .shift])
            prefs.hotkeys.openSnippets = nil
        }
        manager.refresh()

        // Every action is unregistered first, then only the live bindings come back.
        #expect(Set(registrar.unregistered) == Set(HotkeyAction.allCases))
        #expect(registrar.registrations.map(\.action) == [.openHistory])
        #expect(registrar.registrations.last?.modifiers == Int(cmdKey | optionKey | shiftKey))
        #expect(manager.registeredActions == [.openHistory])
        #expect(manager.shortcut(for: .openSnippets) == nil)
    }

    @MainActor
    @Test("Two actions on the same shortcut: the first wins and the duplicate is reported, never registered")
    func duplicateBindings() {
        let (manager, registrar, suite) = makeManager { prefs in
            prefs.hotkeys.openSnippets = HotkeyShortcut.openHistoryDefault
        }
        defer { suite.defaults.removePersistentDomain(forName: suite.suiteName) }

        manager.start()

        #expect(!registrar.registrations.contains { $0.action == .openSnippets })
        #expect(manager.registeredActions == [.openHistory])
        #expect(manager.registrationErrors == [.openSnippets: GlobalHotKeyManager.duplicateIgnoredStatus])
    }

    @MainActor
    @Test("A registration failure keeps the other shortcuts working and reports the Carbon status")
    func registrationFailure() {
        let (manager, registrar, suite) = makeManager()
        defer { suite.defaults.removePersistentDomain(forName: suite.suiteName) }
        registrar.statusFor[.openSnippets] = -9878

        manager.start()

        #expect(manager.registeredActions == [.openHistory])
        #expect(manager.registrationErrors == [.openSnippets: -9878])
    }

    @MainActor
    @Test("A handler install failure stops startup without registering anything")
    func handlerInstallFailure() {
        let (manager, registrar, suite) = makeManager()
        defer { suite.defaults.removePersistentDomain(forName: suite.suiteName) }
        registrar.installStatus = -25200

        manager.start()

        #expect(!manager.isStarted)
        #expect(registrar.registrations.isEmpty)
        #expect(manager.lastError == "全局快捷键处理器注册失败（-25200）。")
    }

    @MainActor
    @Test("A Carbon event for a registered action reaches the handler")
    func handlerDispatch() {
        let suite = TestFixtures.makeUserDefaults()
        defer { suite.defaults.removePersistentDomain(forName: suite.suiteName) }
        let registrar = RecordingRegistrar()
        var received: [HotkeyAction] = []
        let manager = GlobalHotKeyManager(preferences: LocalPreferencesStore(defaults: suite.defaults), registrar: registrar) { action in
            received.append(action)
        }
        manager.start()

        registrar.handler?(.openSnippets)
        manager.stop()
        registrar.handler?(.openHistory)

        #expect(received == [.openSnippets])
    }

    @MainActor
    @Test("Pausing GlobalHotKeyManager unregisters active hotkeys and resuming re-registers them")
    func pauseAndResumeHotKeys() {
        let (manager, registrar, suite) = makeManager()
        defer { suite.defaults.removePersistentDomain(forName: suite.suiteName) }

        manager.start()
        #expect(manager.registeredActions == [.openHistory, .openSnippets])
        #expect(!manager.isPaused)

        manager.setPaused(true)
        #expect(manager.isPaused)
        #expect(manager.registeredActions.isEmpty)
        #expect(registrar.registrations.isEmpty)

        // refresh() while paused stays silent until resumed.
        manager.refresh()
        #expect(registrar.registrations.isEmpty)

        manager.setPaused(false)
        #expect(!manager.isPaused)
        #expect(manager.registeredActions == [.openHistory, .openSnippets])
        #expect(registrar.registrations.count == 2)
    }

    @MainActor
    @Test("Hotkeys carry ⌘⇧ modifiers and display as ⇧⌘V")
    func defaultsDisplay() {
        #expect(HotkeyShortcut.openHistoryDefault.displayString == "⇧⌘V")
        #expect(HotkeyShortcut.openSnippetsDefault.displayString == "⇧⌘B")
        #expect(HotkeyShortcut(keyCode: 0x23, modifiers: [.command, .option, .shift, .control]).displayString == "⌃⌥⇧⌘P")
        #expect(HotkeyShortcut.openHistoryDefault.keyEquivalent == "v")
        #expect(HotkeyShortcut.openHistoryDefault.keyEquivalentModifierMask == [.command, .shift])
    }

    @Test("Modifiers map to and from the Carbon bits and NSEvent.ModifierFlags")
    func modifierMapping() {
        #expect(HotkeyModifier.command.carbonMask == Int(cmdKey))
        #expect(HotkeyModifier.shift.carbonMask == Int(shiftKey))
        #expect(HotkeyModifier.option.carbonMask == Int(optionKey))
        #expect(HotkeyModifier.control.carbonMask == Int(controlKey))

        let all: Set<HotkeyModifier> = [.command, .option, .control, .shift]
        let mask = all.carbonModifiers
        #expect(mask == Int(cmdKey | optionKey | controlKey | shiftKey))
        #expect(Set<HotkeyModifier>(carbonModifiers: mask) == all)
        #expect(Set<HotkeyModifier>(carbonModifiers: Int(alphaLock)) == [])
        #expect(HotkeyModifier(carbonMask: Int(optionKey)) == .option)
        #expect(HotkeyModifier(carbonMask: Int(alphaLock)) == nil)

        let flags = all.keyEquivalentModifierMask
        #expect(flags == [.command, .option, .control, .shift])
        #expect(Set<HotkeyModifier>(keyEquivalentModifierMask: [.command, .capsLock, .function, .numericPad]) == [.command])
        #expect(HotkeyShortcut(keyCode: 0x09, modifiers: [.control, .shift]).carbonModifiers == Int(controlKey | shiftKey))
    }

    @Test("HotkeyShortcut(keyEvent:) needs a non-shift modifier so bare keys keep working")
    func shortcutFromKeyEvent() throws {
        func event(keyCode: UInt16, flags: NSEvent.ModifierFlags) throws -> NSEvent {
            try #require(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: flags, timestamp: 0, windowNumber: 0, context: nil, characters: "v", charactersIgnoringModifiers: "v", isARepeat: false, keyCode: keyCode))
        }

        #expect(HotkeyShortcut(keyEvent: try event(keyCode: 0x09, flags: [.command, .shift])) == HotkeyShortcut.openHistoryDefault)
        #expect(HotkeyShortcut(keyEvent: try event(keyCode: 0x09, flags: [.control, .capsLock])) == HotkeyShortcut(keyCode: 0x09, modifiers: [.control]))
        #expect(HotkeyShortcut(keyEvent: try event(keyCode: 0x09, flags: [])) == nil)
        #expect(HotkeyShortcut(keyEvent: try event(keyCode: 0x09, flags: .shift)) == nil)
    }

    @Test("Virtual key names cover letters, digits, arrows and function keys")
    func virtualKeyNames() {
        #expect(VirtualKeyName.name(keyCode: 0x09) == "V")
        #expect(VirtualKeyName.name(keyCode: 0x1D) == "0")
        #expect(VirtualKeyName.name(keyCode: 0x7E) == "↑")
        #expect(VirtualKeyName.name(keyCode: 0x33) == "⌫")
        #expect(VirtualKeyName.name(keyCode: 0x6B) == "F14")
        #expect(VirtualKeyName.name(keyCode: 0xFF) == "#255")
        #expect(VirtualKeyName.keyEquivalent(keyCode: 0x09) == "v")
        #expect(VirtualKeyName.keyEquivalent(keyCode: 0x2D) == "n")
        #expect(VirtualKeyName.keyEquivalent(keyCode: 0x7E) == String(UnicodeScalar(NSUpArrowFunctionKey)!))
        #expect(VirtualKeyName.keyEquivalent(keyCode: 0x6B) == String(UnicodeScalar(NSF14FunctionKey)!))
        #expect(VirtualKeyName.keyEquivalent(keyCode: 0x24) == "\r")
        #expect(VirtualKeyName.keyEquivalent(keyCode: 0xFF) == "")
    }

    @Test("Ordered bindings follow the menu order and keep nil for disabled shortcuts")
    func orderedBindings() {
        var bindings = HotkeyBindings()
        bindings.openSnippets = nil

        #expect(bindings.orderedBindings.map(\.action) == HotkeyAction.allCases)
        #expect(bindings.orderedBindings.map(\.shortcut) == [HotkeyShortcut.openHistoryDefault, nil, nil])
    }

    @MainActor
    @Test("Sequential Paste is unbound by default, registers once assigned, and collides as the last action")
    func sequentialPasteBinding() {
        let (manager, registrar, suite) = makeManager { prefs in
            prefs.hotkeys.openSnippets = nil
        }
        defer { suite.defaults.removePersistentDomain(forName: suite.suiteName) }
        manager.start()
        #expect(registrar.registrations.map(\.action) == [.openHistory])
        #expect(manager.shortcut(for: .sequentialPaste) == nil)
        #expect(manager.registrationErrors.isEmpty)

        let custom = HotkeyShortcut(keyCode: 0x23, modifiers: [.command, .option])
        manager.preferences.update { prefs in
            prefs.hotkeys.setShortcut(custom, for: .sequentialPaste)
        }
        manager.refresh()

        #expect(manager.registeredActions == [.openHistory, .sequentialPaste])
        #expect(manager.shortcut(for: .sequentialPaste) == custom)
    }

    @MainActor
    @Test("Sequential Paste bound to a combination an earlier action owns is ignored as duplicate")
    func sequentialPasteDuplicate() {
        let (manager, registrar, suite) = makeManager { prefs in
            prefs.hotkeys.sequentialPaste = .openHistoryDefault
        }
        defer { suite.defaults.removePersistentDomain(forName: suite.suiteName) }

        manager.start()

        #expect(registrar.registrations.map(\.action) == [.openHistory, .openSnippets])
        #expect(manager.registeredActions == [.openHistory, .openSnippets])
        #expect(manager.registrationErrors == [.sequentialPaste: GlobalHotKeyManager.duplicateIgnoredStatus])
    }
}
