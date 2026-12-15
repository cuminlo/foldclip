import AppKit
import FoldclipCoreBridge
import os

/// Long-lived services shared by the menu bar UI. Everything is created at launch: the Sync
/// Folder and Local Cache are initialized automatically, with no setup wizard.
@MainActor
final class FoldclipServices {
    private static let log = Logger(subsystem: "com.foldclip.app", category: "capture")

    let preferences: LocalPreferencesStore
    let store: FoldclipStore
    let selfWrites = SelfWriteRegistry()
    let pasteboard: SystemPasteboard
    let focusRestorer = WorkspaceFocusRestorer()
    let monitor: PasteboardMonitor
    let autoPaste: AutoPasteService

    convenience init() throws {
        try self.init(preferences: LocalPreferencesStore())
    }

    init(preferences: LocalPreferencesStore) throws {
        self.preferences = preferences
        store = try FoldclipStore(preferencesStore: preferences)
        pasteboard = SystemPasteboard()
        monitor = PasteboardMonitor(
            snapshotProvider: pasteboard,
            applicationProvider: WorkspaceFrontmostApplicationProvider(),
            filter: PasteboardFilter(selfWrites: selfWrites),
            preferences: { preferences.preferences },
            onCapture: { [store] capture in
                do {
                    try store.capture(capture)
                } catch {
                    // The clip is still on the clipboard and the next change is captured
                    // independently; a full disk or a malformed Sync Folder lands here.
                    Self.log.error("Failed to record clip: \(error.localizedDescription, privacy: .public)")
                }
            }
        )
        autoPaste = AutoPasteService(
            preferences: preferences,
            clipboard: pasteboard,
            selfWrites: selfWrites,
            focusRestorer: focusRestorer,
            dispatcher: PasteKeystrokeDispatcher(),
            store: store
        )
    }
}

@MainActor
final class FoldclipAppDelegate: NSObject, NSApplicationDelegate {
    private var statusItem: NSStatusItem?
    private(set) var services: FoldclipServices?

    func applicationDidFinishLaunching(_ notification: Notification) {
        services = try? FoldclipServices()
        services?.monitor.start()

        NSWorkspace.shared.notificationCenter.addObserver(
            self,
            selector: #selector(applicationActivated(_:)),
            name: NSWorkspace.didActivateApplicationNotification,
            object: nil
        )
        NotificationCenter.default.addObserver(
            self,
            selector: #selector(applicationDeactivated),
            name: NSApplication.didResignActiveNotification,
            object: nil
        )

        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        if let button = item.button {
            if let symbolImage = NSImage(
                systemSymbolName: "doc.on.clipboard",
                accessibilityDescription: "Foldclip"
            ) {
                symbolImage.isTemplate = true
                button.image = symbolImage
            } else {
                button.title = "Foldclip"
            }
            button.toolTip = "Foldclip \(coreVersion())"
        }

        let menu = NSMenu()
        menu.delegate = self
        let versionItem = NSMenuItem(
            title: "Foldclip \(coreVersion())",
            action: nil,
            keyEquivalent: ""
        )
        versionItem.isEnabled = false
        menu.addItem(versionItem)
        menu.addItem(.separator())

        let quitItem = NSMenuItem(
            title: "Quit Foldclip",
            action: #selector(NSApplication.terminate(_:)),
            keyEquivalent: "q"
        )
        menu.addItem(quitItem)

        item.menu = menu
        statusItem = item
    }

    func applicationWillTerminate(_ notification: Notification) {
        services?.monitor.stop()
        services?.store.shutdown()
    }

    @objc private func applicationActivated(_ notification: Notification) {
        services?.store.noteApplicationBecameActive()
    }

    @objc private func applicationDeactivated() {
        services?.store.noteApplicationBecameInactive()
    }
}

extension FoldclipAppDelegate: NSMenuDelegate {
    /// Record the frontmost app before the menu opens so auto-paste can hand focus back.
    func menuNeedsUpdate(_ menu: NSMenu) {
        let frontmost = NSWorkspace.shared.frontmostApplication
        services?.focusRestorer.rememberFrontmostApplication(
            frontmost.map { SourceApplication(bundleIdentifier: $0.bundleIdentifier, localizedName: $0.localizedName) }
        )
    }
}

@main
enum FoldclipAppMain {
    @MainActor
    static func main() {
        let app = NSApplication.shared
        let delegate = FoldclipAppDelegate()
        app.setActivationPolicy(.accessory)
        app.delegate = delegate
        withExtendedLifetime(delegate) {
            app.run()
        }
    }
}
