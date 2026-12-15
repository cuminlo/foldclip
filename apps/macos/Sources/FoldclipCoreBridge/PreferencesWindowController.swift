import AppKit
import SwiftUI

/// Owns the single Preferences window (five tabs, `PreferencesView`). Re-shown on every
/// "Preferences…" activation instead of being recreated, so unsaved forms survive.
@MainActor
public final class PreferencesWindowController: NSWindowController {
    public let model: PreferencesViewModel
    private let draft = PreferencesViewDraft()

    public init(
        store: FoldclipStore,
        preferences: LocalPreferencesStore,
        notifyShortcutsChanged: @escaping () -> Void
    ) {
        model = PreferencesViewModel(
            store: store,
            preferences: preferences,
            notifyShortcutsChanged: notifyShortcutsChanged
        )
        let window = NSWindow(contentViewController: NSHostingController(rootView: PreferencesView(model: model, draft: draft)))
        window.title = "Foldclip Preferences"
        window.styleMask = [.titled, .closable, .miniaturizable]
        window.isReleasedWhenClosed = false
        window.center()
        super.init(window: window)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) is not supported")
    }

    public func show() {
        guard let window else { return }
        if !window.isVisible {
            window.center()
        }
        window.makeKeyAndOrderFront(nil)
        NSApp.activate()
    }
}
