import AppKit
import SwiftUI

/// Owns the single Snippet Manager window. The pending editor draft is saved when the window
/// closes so nothing typed is lost; the window is re-shown rather than recreated.
@MainActor
public final class SnippetManagerWindowController: NSWindowController, NSWindowDelegate {
    public let model: SnippetManagerViewModel
    private let draft = SnippetManagerViewDraft()

    public init(store: FoldclipStore, preferencesStore: LocalPreferencesStore) {
        model = SnippetManagerViewModel(store: store, preferencesStore: preferencesStore)
        let window = NSWindow(contentViewController: NSHostingController(
            rootView: SnippetManagerView(model: model, draft: draft)
        ))
        window.title = "片段管理器"
        window.toolbarStyle = .unified
        window.styleMask = [.titled, .closable, .resizable, .miniaturizable]
        window.isReleasedWhenClosed = false
        let contentSize = window.contentRect(forFrameRect: window.frame).size
        window.setContentSize(NSSize(width: max(contentSize.width, 880), height: max(contentSize.height, 560)))
        window.center()
        super.init(window: window)
        window.delegate = self
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) is not supported")
    }

    public func show() {
        if model.selection == nil {
            model.selectGroup(model.groups.first?.id)
        }
        if draft.expandedGroups.isEmpty, let selected = model.selectedGroupID {
            draft.expandedGroups.insert(selected)
        }
        guard let window else { return }
        window.makeKeyAndOrderFront(nil)
        NSApp.activate()
    }

    public func windowWillClose(_ notification: Notification) {
        model.saveAllDraftsIfNeeded()
    }
}
