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
    let panel: FloatingPanelController
    let hotKeys: GlobalHotKeyManager
    /// The Preferences and Snippet Manager windows are built on first use so launching stays cheap.
    lazy var preferencesWindow = PreferencesWindowController(
        store: store,
        preferences: preferences,
        notifyShortcutsChanged: { [hotKeys] in hotKeys.refresh() }
    )
    lazy var snippetManagerWindow = SnippetManagerWindowController(store: store, preferencesStore: preferences)
    lazy var status = StatusBarController(preferences: preferences, store: store, actions: statusActions())

    convenience init() throws {
        try self.init(preferences: LocalPreferencesStore())
    }

    init(preferences: LocalPreferencesStore) throws {
        self.preferences = preferences
        let store = try FoldclipStore(preferencesStore: preferences)
        self.store = store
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
        panel = FloatingPanelController(
            state: PanelNavigationState(dataSource: PanelNavigationState.DataSource(
                searchClips: { try store.search($0) },
                searchSnippets: { try store.searchSnippets($0) },
                foldGroupClips: { try store.foldGroupClips(groupIndex: $0) }
            )),
            dependencies: FloatingPanelController.Dependencies(
                store: store,
                preferences: preferences,
                autoPaste: autoPaste,
                frontmostApplication: WorkspaceFrontmostApplicationProvider(),
                focusRestorer: focusRestorer
            )
        )
        hotKeys = GlobalHotKeyManager(preferences: preferences, handler: Self.handleHotKey(store: store, preferences: preferences, panel: panel))
    }

    /// Menu actions; both windows are singletons that are re-shown on every activation.
    private func statusActions() -> StatusBarController.Actions {
        let toggleRecording = { [preferences, panel] in
            preferences.setRecordingPaused(!preferences.preferences.recordingPaused)
            panel.showNotice(preferences.preferences.recordingPaused ? "Recording paused" : "Recording resumed")
        }
        return StatusBarController.Actions(
            openHistory: { [panel] in panel.show(mode: .history) },
            openSnippets: { [panel] in panel.show(mode: .snippets) },
            toggleRecording: toggleRecording,
            clearHistory: { [panel] in panel.clearHistoryWithConfirmation() },
            openSnippetManager: { [weak self] in self?.snippetManagerWindow.show() },
            openPreferences: { [weak self] in self?.preferencesWindow.show() },
            reconcile: { [store, panel] in
                do {
                    try store.reconcile()
                    store.refresh()
                    panel.showNotice("Reconciled with the Sync Folder")
                } catch {
                    panel.showNotice(error.localizedDescription)
                }
            },
            dismissConflicts: { [store] in store.clearSnippetConflicts() },
            quit: { NSApplication.shared.terminate(nil) }
        )
    }

    private static func handleHotKey(
        store: FoldclipStore,
        preferences: LocalPreferencesStore,
        panel: FloatingPanelController
    ) -> @MainActor (HotkeyAction) -> Void {
        { action in
            switch action {
            case .openHistory:
                panel.show(mode: .history)
            case .openSnippets:
                panel.show(mode: .snippets)
            case .toggleRecording:
                preferences.setRecordingPaused(!preferences.preferences.recordingPaused)
            case .clearHistory:
                panel.clearHistoryWithConfirmation()
            }
        }
    }
}

@MainActor
final class FoldclipAppDelegate: NSObject, NSApplicationDelegate {
    private(set) var services: FoldclipServices?

    func applicationDidFinishLaunching(_ notification: Notification) {
        guard let services = try? FoldclipServices() else { return }
        self.services = services
        services.monitor.start()
        services.status.install()
        services.hotKeys.start()
        services.preferences.preferences.theme.applyToApplication()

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
    }

    func applicationWillTerminate(_ notification: Notification) {
        services?.hotKeys.stop()
        services?.monitor.stop()
        services?.status.remove()
        services?.store.shutdown()
    }

    @objc private func applicationActivated(_ notification: Notification) {
        services?.store.noteApplicationBecameActive()
    }

    @objc private func applicationDeactivated() {
        services?.store.noteApplicationBecameInactive()
    }
}

@main
enum FoldclipAppMain {
    @MainActor
    static func main() {
        let app = NSApplication.shared
        let delegate = FoldclipAppDelegate()
        app.setActivationPolicy(.accessory)
        AppMainMenu.install()
        app.delegate = delegate
        withExtendedLifetime(delegate) {
            app.run()
        }
    }
}
