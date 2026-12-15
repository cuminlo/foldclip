import AppKit
import Foundation
import Observation

/// Editor state of the Snippet Manager window. Every mutation goes through `FoldclipStore`
/// (and therefore the core, which writes the `.md` files); the view model only owns the
/// selection and the unsaved draft of the snippet being edited.
@MainActor
@Observable
public final class SnippetManagerViewModel {
    /// Id of the core's built-in group; it cannot be renamed, re-ordered or deleted.
    public static let uncategorizedGroupID = "__uncategorized__"

    public let store: FoldclipStore
    public let preferencesStore: LocalPreferencesStore

    public private(set) var selectedGroupID: String?
    public private(set) var selectedSnippetPath: String?
    public private(set) var draftTitle = ""
    public private(set) var draftBody = ""
    public var lastError: String?
    /// Path of the snippet most recently written, for the "Saved" status line.
    public private(set) var lastSavedPath: String?

    @ObservationIgnored private var loadedTitle = ""
    @ObservationIgnored private var loadedBody = ""

    public init(store: FoldclipStore, preferencesStore: LocalPreferencesStore) {
        self.store = store
        self.preferencesStore = preferencesStore
        observeStore()
    }

    // MARK: - Store observation

    /// The store reloads `snippets` / `snippetGroups` when the core reports `SnippetsChanged`
    /// (another device synced the Sync Folder, a Reconcile ran, …). Re-sync the window's
    /// selection and draft whenever that happens.
    private func observeStore() {
        withObservationTracking {
            _ = store.snippetGroups
            _ = store.snippets
        } onChange: { [weak self] in
            Task { @MainActor in
                guard let self else { return }
                self.handleStoreSnippetsChanged()
                self.observeStore()
            }
        }
    }

    /// Applies a store reload to the window: a vanished selected group or snippet clears the
    /// selection, an externally edited selected snippet reloads into the editor when no local
    /// edits are pending (a pending draft is never overwritten), and a now-empty selection of
    /// a still-existing group falls back to its first snippet.
    public func handleStoreSnippetsChanged() {
        if selectedGroupID != nil, selectedGroup == nil {
            selectedGroupID = nil
            loadDraft(from: nil)
            return
        }
        if selectedSnippetPath == nil, let groupID = selectedGroupID,
           let first = store.snippets.first(where: { $0.summary.groupId == groupID }) {
            loadDraft(from: first.summary.relativePath)
            return
        }
        guard let path = selectedSnippetPath else { return }
        guard let snippet = snippet(at: path) else {
            loadDraft(from: nil)
            return
        }
        guard !isDirty else { return }
        if snippet.summary.title != loadedTitle || snippet.body != loadedBody {
            loadDraft(from: path)
        }
    }

    // MARK: - Read model

    public var groups: [SnippetGroup] { store.snippetGroups }

    public var selectedGroup: SnippetGroup? {
        groups.first { $0.id == selectedGroupID }
    }

    public var selectedSnippet: Snippet? {
        snippet(at: selectedSnippetPath)
    }

    /// Snippets listed under the selected group, in the core's display order.
    public var snippetsInSelectedGroup: [Snippet] {
        guard let selectedGroupID else { return [] }
        return store.snippets.filter { $0.summary.groupId == selectedGroupID }
    }

    public var usesMonospaceEditor: Bool {
        preferencesStore.preferences.snippetEditorUsesMonospace
    }

    /// Relative path shown in the editor's corner, or `nil` while nothing is selected.
    public var selectedRelativePath: String? {
        selectedSnippet?.summary.relativePath
    }

    public var isDirty: Bool {
        selectedSnippetPath != nil && (draftTitle != loadedTitle || draftBody != loadedBody)
    }

    /// A draft can only be saved with a non-blank title.
    public var canSave: Bool {
        isDirty && !draftTitle.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    private func snippet(at path: String?) -> Snippet? {
        guard let path else { return nil }
        return store.snippets.first { $0.summary.relativePath == path }
    }

    // MARK: - Selection

    /// Selects a group; the snippet selection follows into that group (or clears).
    public func selectGroup(_ groupID: String?) {
        saveDraftIfNeeded()
        selectedGroupID = groupID
        if let first = groupID.flatMap({ id in store.snippets.first { $0.summary.groupId == id } }) {
            loadDraft(from: first.summary.relativePath)
        } else {
            loadDraft(from: nil)
        }
    }

    /// Selects a snippet, saving any pending draft of the previously selected one first.
    public func selectSnippet(relativePath: String?) {
        saveDraftIfNeeded()
        loadDraft(from: relativePath)
    }

    private func loadDraft(from relativePath: String?) {
        selectedSnippetPath = relativePath
        let snippet = snippet(at: relativePath)
        loadedTitle = snippet?.summary.title ?? ""
        loadedBody = snippet?.body ?? ""
        draftTitle = loadedTitle
        draftBody = loadedBody
    }

    // MARK: - Draft editing

    public func setTitle(_ title: String) {
        draftTitle = title
    }

    public func setBody(_ body: String) {
        draftBody = body
    }

    public func setUsesMonospaceEditor(_ enabled: Bool) {
        preferencesStore.setSnippetEditorUsesMonospace(enabled)
    }

    // MARK: - Saving

    /// Writes the draft through the core (atomic `.md` write) and reloads it from the result.
    @discardableResult
    public func saveDraft() throws -> Snippet? {
        guard isDirty, let path = selectedSnippetPath else { return selectedSnippet }
        let title = draftTitle.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !title.isEmpty else {
            throw SnippetManagerError.blankTitle
        }
        do {
            let updated = try store.updateSnippet(
                relativePath: path,
                request: UpdateSnippetRequest(title: title, body: draftBody, order: .keep, enabled: nil)
            )
            store.refresh()
            loadDraft(from: updated.summary.relativePath)
            lastSavedPath = updated.summary.relativePath
            lastError = nil
            return updated
        } catch {
            lastError = error.localizedDescription
            throw error
        }
    }

    /// Saves when the draft is valid; a blank title is reported instead of written.
    public func saveDraftIfNeeded() {
        guard isDirty else { return }
        do {
            try saveDraft()
        } catch {
            lastError = error.localizedDescription
        }
    }

    // MARK: - Groups

    @discardableResult
    public func createGroup(named name: String) throws -> SnippetGroup {
        let name = trimmed(name)
        guard !name.isEmpty else {
            throw SnippetManagerError.blankName
        }
        do {
            let group = try store.createSnippetGroup(
                CreateSnippetGroupRequest(name: name, order: nil, enabled: true)
            )
            store.refresh()
            lastError = nil
            return group
        } catch {
            lastError = error.localizedDescription
            throw error
        }
    }

    public func renameGroup(groupID: String, to name: String) throws {
        let name = trimmed(name)
        guard !name.isEmpty else {
            throw SnippetManagerError.blankName
        }
        do {
            try store.updateSnippetGroup(
                groupId: groupID,
                request: UpdateSnippetGroupRequest(name: name, order: .keep, enabled: nil)
            )
            store.refresh()
            lastError = nil
        } catch {
            lastError = error.localizedDescription
            throw error
        }
    }

    public func setGroupEnabled(_ enabled: Bool, groupID: String) throws {
        do {
            try store.updateSnippetGroup(
                groupId: groupID,
                request: UpdateSnippetGroupRequest(name: nil, order: .keep, enabled: enabled)
            )
            store.refresh()
            lastError = nil
        } catch {
            lastError = error.localizedDescription
            throw error
        }
    }

    public func deleteGroup(groupID: String) throws {
        do {
            try store.deleteSnippetGroup(groupId: groupID)
            store.refresh()
            if selectedGroupID == groupID {
                selectGroup(groups.first?.id)
            }
            lastError = nil
        } catch {
            lastError = error.localizedDescription
            throw error
        }
    }

    /// Moves a group one slot up (-1) or down (+1). Groups are re-numbered by their current
    /// display order with the moved one swapped, so a single explicit `order` per group results.
    public func moveGroup(groupID: String, by offset: Int) throws {
        var ordered = groups.map(\.id).filter { $0 != Self.uncategorizedGroupID }
        guard let index = ordered.firstIndex(of: groupID) else { return }
        let target = index + offset
        guard ordered.indices.contains(target) else { return }
        ordered.swapAt(index, target)
        for (position, id) in ordered.enumerated() where groups.first(where: { $0.id == id })?.order != Int32(position) {
            try store.updateSnippetGroup(
                groupId: id,
                request: UpdateSnippetGroupRequest(name: nil, order: .set(Int32(position)), enabled: nil)
            )
        }
        store.refresh()
    }

    // MARK: - Snippets

    @discardableResult
    public func createSnippet(inGroup groupID: String, title: String) throws -> Snippet {
        let title = trimmed(title)
        guard !title.isEmpty else {
            throw SnippetManagerError.blankTitle
        }
        do {
            let snippet = try store.createSnippet(
                CreateSnippetRequest(groupId: groupID, title: title, body: "", order: nil, enabled: true)
            )
            store.refresh()
            selectedGroupID = groupID
            loadDraft(from: snippet.summary.relativePath)
            lastError = nil
            return snippet
        } catch {
            lastError = error.localizedDescription
            throw error
        }
    }

    public func deleteSnippet(relativePath: String) throws {
        do {
            try store.deleteSnippet(relativePath: relativePath)
            store.refresh()
            if selectedSnippetPath == relativePath {
                loadDraft(from: snippetsInSelectedGroup.first?.summary.relativePath)
            }
            lastError = nil
        } catch {
            lastError = error.localizedDescription
            throw error
        }
    }

    public func setSnippetEnabled(_ enabled: Bool, relativePath: String) throws {
        do {
            try store.updateSnippet(
                relativePath: relativePath,
                request: UpdateSnippetRequest(title: nil, body: nil, order: .keep, enabled: enabled)
            )
            store.refresh()
            lastError = nil
        } catch {
            lastError = error.localizedDescription
            throw error
        }
    }

    /// Moves a snippet one slot up (-1) or down (+1) inside its group, re-numbering the group's
    /// snippets by their current display order with the moved one swapped.
    public func moveSnippet(relativePath: String, by offset: Int) throws {
        guard let snippet = snippet(at: relativePath) else { return }
        let siblings = store.snippets.filter { $0.summary.groupId == snippet.summary.groupId }
        var ordered = siblings.map(\.summary.relativePath)
        guard let index = ordered.firstIndex(of: relativePath) else { return }
        let target = index + offset
        guard ordered.indices.contains(target) else { return }
        ordered.swapAt(index, target)
        for (position, path) in ordered.enumerated()
        where siblings.first(where: { $0.summary.relativePath == path })?.summary.order != Int32(position) {
            try store.updateSnippet(
                relativePath: path,
                request: UpdateSnippetRequest(title: nil, body: nil, order: .set(Int32(position)), enabled: nil)
            )
        }
        store.refresh()
    }

    // MARK: - Finder & external editor

    /// Reveals the given snippet, or every snippet of the selected group, in Finder.
    public func revealInFinder(relativePath: String?) {
        let paths = relativePath.map { [$0] } ?? snippetsInSelectedGroup.map(\.summary.relativePath)
        let urls = paths.compactMap { store.snippetFileURL(relativePath: $0) }
        guard !urls.isEmpty else { return }
        NSWorkspace.shared.activateFileViewerSelecting(urls)
    }

    /// Opens the file in the default application for `.md` documents (the "external editor").
    public func openInExternalEditor(relativePath: String) {
        guard let url = store.snippetFileURL(relativePath: relativePath) else {
            lastError = SnippetManagerError.fileUnavailable.localizedDescription
            return
        }
        if !NSWorkspace.shared.open(url) {
            lastError = SnippetManagerError.fileUnavailable.localizedDescription
        }
    }

    private func trimmed(_ text: String) -> String {
        text.trimmingCharacters(in: .whitespacesAndNewlines)
    }
}

public enum SnippetManagerError: LocalizedError, Equatable {
    case blankTitle
    case blankName
    case fileUnavailable

    public var errorDescription: String? {
        switch self {
        case .blankTitle: "A Snippet needs a title."
        case .blankName: "A Snippet Group needs a name."
        case .fileUnavailable: "That Snippet file is no longer available in the Sync Folder."
        }
    }
}
