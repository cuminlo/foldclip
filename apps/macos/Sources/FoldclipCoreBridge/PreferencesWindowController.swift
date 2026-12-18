import AppKit
import SwiftUI

/// Owns the single Settings window (five sidebar categories, `PreferencesView`). Re-shown on every
/// "设置…" activation instead of being recreated, so unsaved forms survive.
@MainActor
public final class PreferencesWindowController: NSWindowController, NSWindowDelegate {
    public let model: PreferencesViewModel
    private let draft = PreferencesViewDraft()

    public init(
        store: FoldclipStore,
        preferences: LocalPreferencesStore,
        copyToPasteboard: ((String) -> Void)? = nil,
        notifyShortcutsChanged: @escaping () -> Void,
        setHotKeysPaused: @escaping (Bool) -> Void = { _ in }
    ) {
        model = PreferencesViewModel(
            store: store,
            preferences: preferences,
            copyToPasteboard: copyToPasteboard,
            notifyShortcutsChanged: notifyShortcutsChanged,
            setHotKeysPaused: setHotKeysPaused
        )
        let window = NSWindow(contentViewController: NSHostingController(rootView: PreferencesView(model: model, draft: draft)))
        window.title = "Foldclip 设置"
        window.toolbarStyle = .unified
        window.styleMask = [.titled, .closable, .resizable, .miniaturizable]
        window.isReleasedWhenClosed = false
        window.contentMinSize = NSSize(width: 680, height: 480)
        window.setContentSize(NSSize(width: 720, height: 540))
        window.center()
        super.init(window: window)
        window.delegate = self
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) is not supported")
    }

    public func show() {
        guard let window else { return }
        model.load()
        if !window.isVisible {
            window.center()
        }
        if draft.selectedTab == .privacy {
            model.resolveBlockedApplications()
        }
        window.makeKeyAndOrderFront(nil)
        NSApp.activate()
    }

    public func windowWillClose(_ notification: Notification) {
        model.recordingAction = nil
        model.clearShortcutConflict()
        model.clearResolvedBlockedApplications()
    }
}
