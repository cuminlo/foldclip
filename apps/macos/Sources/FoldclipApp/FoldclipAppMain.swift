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
    let syncAutoCopy: SyncAutoCopyService
    let autoPaste: AutoPasteService
    let panel: FloatingPanelController
    let sequentialPaste: SequentialPasteService
    let hotKeys: GlobalHotKeyManager
    let wakeObserver: SystemWakeReconcileObserver
    /// The Preferences, Snippet Manager and About windows are built on first use so launching stays cheap.
    lazy var preferencesWindow = PreferencesWindowController(
        store: store,
        preferences: preferences,
        copyToPasteboard: { [pasteboard, selfWrites] text in
            let changeCount = pasteboard.write(text: text, markingInternal: true)
            selfWrites.register(changeCount: changeCount)
        },
        notifyShortcutsChanged: { [hotKeys] in hotKeys.refresh() },
        setHotKeysPaused: { [hotKeys] paused in hotKeys.setPaused(paused) }
    )
    lazy var snippetManagerWindow = SnippetManagerWindowController(store: store, preferencesStore: preferences)
    lazy var aboutWindow = AboutWindowController()
    lazy var status = StatusBarController(preferences: preferences, store: store, actions: statusActions())

    convenience init() throws {
        try self.init(preferences: LocalPreferencesStore())
    }

    init(preferences: LocalPreferencesStore) throws {
        self.preferences = preferences
        let store = try FoldclipStore(preferencesStore: preferences)
        self.store = store
        let pasteboard = SystemPasteboard()
        self.pasteboard = pasteboard
        let monitor = PasteboardMonitor(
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
        self.monitor = monitor
        let syncAutoCopy = SyncAutoCopyService(
            preferences: { preferences.preferences },
            clipboard: pasteboard,
            selfWrites: selfWrites,
            loadText: { [weak store] relativePath in
                guard let store else { throw FoldclipStoreError.engineNotOpen }
                return try store.clipText(relativePath: relativePath)
            },
            loadImage: { [weak store] relativePath in
                guard let store else { throw FoldclipStoreError.engineNotOpen }
                return try store.uncachedClipImage(relativePath: relativePath)
            },
            lastNonSelfChangeObservedAt: { [weak monitor] in monitor?.lastNonSelfChangeObservedAt }
        )
        self.syncAutoCopy = syncAutoCopy
        store.onSyncAutoCopyCandidate = { [weak syncAutoCopy] relativePath, createdAtMs, kind in
            syncAutoCopy?.handleCandidate(relativePath: relativePath, createdAtMs: createdAtMs, kind: kind)
        }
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
        let sequentialPaste = SequentialPasteService(
            store: store,
            autoPaste: autoPaste,
            panel: panel,
            frontmostApplication: WorkspaceFrontmostApplicationProvider(),
            pasteboard: pasteboard,
            selfWrites: selfWrites,
            notify: { [panel] message in panel.showNotice(message) }
        )
        self.sequentialPaste = sequentialPaste
        syncAutoCopy.onClipboardWritten = { [weak sequentialPaste] _ in
            sequentialPaste?.noteExternalClipboardWrite()
        }
        hotKeys = GlobalHotKeyManager(
            preferences: preferences,
            handler: Self.handleHotKey(panel: panel, sequentialPaste: sequentialPaste)
        )
        wakeObserver = SystemWakeReconcileObserver { [store] in
            store.requestReconcile()
        }
        // The panel's「管理片段…」button and the menu bar item open the same singleton window.
        panel.dependencies.openSnippetManagement = { [weak self] in
            self?.snippetManagerWindow.show()
        }
    }

    /// Menu actions; every window is a singleton that is re-shown on each activation.
    private func statusActions() -> StatusBarController.Actions {
        StatusBarController.Actions(
            openHistory: { [panel] in panel.show(mode: .history) },
            openSnippets: { [panel] in panel.show(mode: .snippets) },
            clearHistory: { [panel] in panel.clearHistoryWithConfirmation() },
            openSnippetManager: { [weak self] in self?.snippetManagerWindow.show() },
            openPreferences: { [weak self] in self?.preferencesWindow.show() },
            openAbout: { [weak self] in self?.aboutWindow.show() },
            dismissConflicts: { [store] in store.clearSnippetConflicts() },
            quit: { NSApplication.shared.terminate(nil) }
        )
    }

    private static func handleHotKey(
        panel: FloatingPanelController,
        sequentialPaste: SequentialPasteService
    ) -> @MainActor (HotkeyAction) -> Void {
        { action in
            switch action {
            case .openHistory:
                panel.show(mode: .history)
            case .openSnippets:
                panel.show(mode: .snippets)
            case .sequentialPaste:
                sequentialPaste.trigger()
            }
        }
    }
}

@MainActor
final class FoldclipAppDelegate: NSObject, NSApplicationDelegate {
    private(set) var services: FoldclipServices?
    private var activityObserver: ApplicationActivityObserver?
    private let makeServices: @MainActor () throws -> FoldclipServices
    private let onStartupFailure: @MainActor (Error) -> Void

    init(
        makeServices: @escaping @MainActor () throws -> FoldclipServices = { try FoldclipServices() },
        onStartupFailure: @escaping @MainActor (Error) -> Void = StartupBootstrap.presentFatalStartupErrorAndTerminate
    ) {
        self.makeServices = makeServices
        self.onStartupFailure = onStartupFailure
        super.init()
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        guard let services = StartupBootstrap.run(makeServices: makeServices, onFailure: onStartupFailure) else {
            return
        }
        self.services = services
        services.monitor.start()
        services.status.install()
        services.hotKeys.start()
        services.wakeObserver.start()
        services.preferences.preferences.theme.applyToApplication()

        let activityObserver = ApplicationActivityObserver(
            onBecomeActive: { [weak self] in
                self?.services?.store.noteApplicationBecameActive()
            },
            onBecomeInactive: { [weak self] in
                self?.services?.store.noteApplicationBecameInactive()
            }
        )
        activityObserver.start()
        self.activityObserver = activityObserver
    }

    func applicationWillTerminate(_ notification: Notification) {
        activityObserver?.stop()
        activityObserver = nil
        services?.wakeObserver.stop()
        services?.hotKeys.stop()
        services?.monitor.stop()
        services?.status.remove()
        services?.store.shutdown()
    }
}

@main
enum FoldclipAppMain {
    @MainActor
    static func main() {
        let app = NSApplication.shared
        let delegate = FoldclipAppDelegate()
        app.setActivationPolicy(.accessory)
        AppMainMenu.install(about: { [delegate] in delegate.services?.aboutWindow.show() })
        app.delegate = delegate
        withExtendedLifetime(delegate) {
            app.run()
        }
    }
}
