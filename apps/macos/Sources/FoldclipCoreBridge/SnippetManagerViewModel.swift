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
    public static let uncategorizedGroupID = PanelNavigationState.defaultGroupID
    public static let uncategorizedGroupDisplayName = PanelNavigationState.uncategorizedGroupDisplayName
    public static let defaultGroupName = PanelNavigationState.defaultCreatedGroupName
    /// The Placeholder Title (GLOSSARY), owned by the core: the title a new snippet gets before
    /// the editor names it, after which the file follows every saved title.
    public static let placeholderTitle = placeholderSnippetTitle()

    public enum Selection: Equatable, Hashable, Sendable {
        case group(String)
        case snippet(String)
    }

    public static func isBuiltInUncategorized(_ groupID: String) -> Bool {
        groupID == uncategorizedGroupID
    }

    public static func displayName(for group: SnippetGroup) -> String {
        group.displayName
    }

    public func relativeDirectoryPath(for group: SnippetGroup) -> String {
        if !Self.isBuiltInUncategorized(group.id) {
            return group.id
        }
        if let samplePath = store.snippets.first(where: { $0.summary.groupId == group.id })?.summary.relativePath,
           let slash = samplePath.lastIndex(of: "/") {
            return String(samplePath[..<slash])
        }
        return "同步文件夹（未分组）"
    }

    public let store: FoldclipStore
    public let preferencesStore: LocalPreferencesStore

    public private(set) var selection: Selection?
    public private(set) var selectedGroupID: String?
    public private(set) var selectedSnippetPath: String?
    public private(set) var draftTitle = ""
    public private(set) var draftBody = ""
    public private(set) var draftGroupName = ""
    public var lastError: String?
    /// Path of the snippet most recently written, for the "Saved" status line.
    public private(set) var lastSavedPath: String?
    public private(set) var lastSavedGroupID: String?
    public private(set) var titleFocusRequestID = 0

    @ObservationIgnored private var loadedTitle = ""
    @ObservationIgnored private var loadedBody = ""
    @ObservationIgnored private var loadedGroupName = ""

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

    /// Applies a store reload to the window: a vanished selected group falls back to cleared
    /// selection; an externally renamed group updates its inline name draft if clean; an externally
    /// edited selected snippet reloads when no local edits are pending; a vanished selected snippet
    /// falls back to its group's detail page when the group still exists.
    public func handleStoreSnippetsChanged() {
        switch selection {
        case .group(let groupID):
            guard let group = groups.first(where: { $0.id == groupID }) else {
                selection = nil
                selectedGroupID = nil
                loadDraft(from: nil)
                loadGroupNameDraft(from: nil)
                return
            }
            if !isGroupNameDirty {
                let display = Self.displayName(for: group)
                if display != loadedGroupName {
                    loadGroupNameDraft(from: group)
                }
            }
        case .snippet(let path):
            guard let snippet = snippet(at: path) else {
                loadDraft(from: nil)
                if let groupID = selectedGroupID, let group = groups.first(where: { $0.id == groupID }) {
                    selection = .group(groupID)
                    loadGroupNameDraft(from: group)
                } else {
                    selection = nil
                    selectedGroupID = nil
                    loadGroupNameDraft(from: nil)
                }
                return
            }
            selectedGroupID = snippet.summary.groupId
            guard !isDirty else { return }
            if snippet.summary.title != loadedTitle || snippet.body != loadedBody {
                loadDraft(from: path)
            }
        case nil:
            break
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

    /// Snippets listed under the given group, in the core's display order.
    public func snippets(inGroup groupID: String) -> [Snippet] {
        store.snippets.filter { $0.summary.groupId == groupID }
    }

    /// Snippets listed under the selected group, in the core's display order.
    public var snippetsInSelectedGroup: [Snippet] {
        guard let selectedGroupID else { return [] }
        return snippets(inGroup: selectedGroupID)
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

    public var isGroupNameDirty: Bool {
        guard case .group(let id) = selection, !Self.isBuiltInUncategorized(id) else {
            return false
        }
        return draftGroupName != loadedGroupName
    }

    public var canSaveGroupName: Bool {
        isGroupNameDirty && !trimmed(draftGroupName).isEmpty
    }

    private var canMutateSelected: Bool {
        switch selection {
        case .group(let groupID):
            return !Self.isBuiltInUncategorized(groupID) && selectedGroup != nil
        case .snippet:
            return selectedSnippet != nil
        case nil:
            return false
        }
    }

    public var canToggleSelectedEnabled: Bool {
        canMutateSelected
    }

    public var isSelectedEnabled: Bool {
        switch selection {
        case .group:
            return selectedGroup?.enabled ?? false
        case .snippet:
            return selectedSnippet?.summary.enabled ?? false
        case nil:
            return false
        }
    }

    public var canDeleteSelected: Bool {
        canMutateSelected
    }

    public var canRevealInFinder: Bool {
        switch selection {
        case .group:
            return selectedGroup != nil && store.syncFolderURL != nil
        case .snippet(let path):
            return store.snippetFileURL(relativePath: path) != nil
        case nil:
            return false
        }
    }

    public var canOpenInExternalEditor: Bool {
        guard case .snippet(let path) = selection else { return false }
        return store.snippetFileURL(relativePath: path) != nil
    }

    private func snippet(at path: String?) -> Snippet? {
        guard let path else { return nil }
        return store.snippets.first { $0.summary.relativePath == path }
    }

    // MARK: - Selection

    public func select(_ newSelection: Selection?) {
        switch newSelection {
        case .group(let groupID):
            selectGroup(groupID)
        case .snippet(let relativePath):
            selectSnippet(relativePath: relativePath)
        case nil:
            saveAllDraftsIfNeeded()
            selection = nil
            selectedGroupID = nil
            loadDraft(from: nil)
            loadGroupNameDraft(from: nil)
        }
    }

    /// Selects a group and opens its Group Detail view without auto-selecting a child snippet.
    public func selectGroup(_ groupID: String?) {
        saveAllDraftsIfNeeded()
        resetSelectionToGroup(groupID)
    }

    private func resetSelectionToGroup(_ groupID: String?) {
        selectedGroupID = groupID
        selection = groupID.map(Selection.group)
        loadDraft(from: nil)
        loadGroupNameDraft(from: selectedGroup)
    }

    /// Selects a snippet, saving any pending draft first.
    public func selectSnippet(relativePath: String?) {
        saveAllDraftsIfNeeded()
        loadGroupNameDraft(from: nil)
        if let relativePath, let snippet = snippet(at: relativePath) {
            selection = .snippet(relativePath)
            selectedGroupID = snippet.summary.groupId
            loadDraft(from: relativePath)
        } else {
            selection = nil
            selectedGroupID = nil
            loadDraft(from: nil)
        }
    }

    private func loadDraft(from relativePath: String?) {
        selectedSnippetPath = relativePath
        let snippet = snippet(at: relativePath)
        loadedTitle = snippet?.summary.title ?? ""
        loadedBody = snippet?.body ?? ""
        draftTitle = loadedTitle
        draftBody = loadedBody
    }

    private func loadGroupNameDraft(from group: SnippetGroup?) {
        let name = group.map(Self.displayName(for:)) ?? ""
        loadedGroupName = name
        draftGroupName = name
    }

    // MARK: - Draft editing

    public func setTitle(_ title: String) {
        draftTitle = title
    }

    public func setBody(_ body: String) {
        draftBody = body
    }

    public func setGroupName(_ name: String) {
        draftGroupName = name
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
            // The core renames the file to follow a changed title; the selection must follow
            // before the reload, or the observer would see it vanish and fall back to the
            // group, discarding the draft.
            selection = .snippet(updated.summary.relativePath)
            store.refresh()
            loadDraft(from: updated.summary.relativePath)
            lastSavedPath = updated.summary.relativePath
            lastError = nil
            return updated
        } catch {
            lastError = FoldclipStore.userFacingErrorMessage(for: error)
            throw error
        }
    }

    /// Saves when the draft is valid; a blank title is reported instead of written.
    @discardableResult
    public func saveDraftIfNeeded() -> Bool {
        guard isDirty else { return true }
        return attemptSave { _ = try saveDraft() }
    }

    public func saveGroupName() throws {
        guard case .group(let groupID) = selection else { return }
        guard !Self.isBuiltInUncategorized(groupID) else {
            throw SnippetManagerError.builtInGroupReadOnly
        }
        guard isGroupNameDirty else { return }
        let name = trimmed(draftGroupName)
        guard !name.isEmpty else {
            throw SnippetManagerError.blankName
        }
        try renameGroup(groupID: groupID, to: name)
        loadedGroupName = name
        draftGroupName = name
        lastSavedGroupID = groupID
        lastError = nil
    }

    @discardableResult
    public func saveGroupNameIfNeeded() -> Bool {
        guard isGroupNameDirty else { return true }
        return attemptSave { try saveGroupName() }
    }

    @discardableResult
    public func saveAllDraftsIfNeeded() -> Bool {
        let snippetSaved = saveDraftIfNeeded()
        let groupSaved = saveGroupNameIfNeeded()
        return snippetSaved && groupSaved
    }

    private func attemptSave(_ operation: () throws -> Void) -> Bool {
        do {
            try operation()
            return true
        } catch {
            lastError = FoldclipStore.userFacingErrorMessage(for: error)
            return false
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
            lastError = FoldclipStore.userFacingErrorMessage(for: error)
            throw error
        }
    }

    public func renameGroup(groupID: String, to name: String) throws {
        guard !Self.isBuiltInUncategorized(groupID) else {
            throw SnippetManagerError.builtInGroupReadOnly
        }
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
            lastError = FoldclipStore.userFacingErrorMessage(for: error)
            throw error
        }
    }

    public func setGroupEnabled(_ enabled: Bool, groupID: String) throws {
        guard !Self.isBuiltInUncategorized(groupID) else {
            throw SnippetManagerError.builtInGroupReadOnly
        }
        do {
            try store.updateSnippetGroup(
                groupId: groupID,
                request: UpdateSnippetGroupRequest(name: nil, order: .keep, enabled: enabled)
            )
            store.refresh()
            lastError = nil
        } catch {
            lastError = FoldclipStore.userFacingErrorMessage(for: error)
            throw error
        }
    }

    public func deleteGroup(groupID: String) throws {
        guard !Self.isBuiltInUncategorized(groupID) else {
            throw SnippetManagerError.builtInGroupReadOnly
        }
        do {
            try store.deleteSnippetGroup(groupId: groupID)
            store.refresh()
            if selectedGroupID == groupID {
                resetSelectionToGroup(groups.first?.id)
            }
            lastError = nil
        } catch {
            lastError = FoldclipStore.userFacingErrorMessage(for: error)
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

    /// Zero-modal quick creation: creates a snippet with the default title in the explicit,
    /// currently selected, or first available group; if no group exists yet, creates "默认片段" first.
    @discardableResult
    public func createQuickSnippet(inGroup explicitGroupID: String? = nil) throws -> Snippet {
        let savedPreviousDrafts = saveAllDraftsIfNeeded()
        let preservedSaveError = savedPreviousDrafts ? nil : lastError
        let targetGroupID: String
        if let explicitGroupID {
            targetGroupID = explicitGroupID
        } else if let selectedGroupID, groups.contains(where: { $0.id == selectedGroupID }) {
            targetGroupID = selectedGroupID
        } else if let firstGroupID = groups.first?.id {
            targetGroupID = firstGroupID
        } else {
            let defaultGroup = try createGroup(named: Self.defaultGroupName)
            targetGroupID = defaultGroup.id
        }
        let created = try createSnippet(inGroup: targetGroupID, title: Self.placeholderTitle)
        if let preservedSaveError {
            lastError = preservedSaveError
        }
        titleFocusRequestID += 1
        return created
    }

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
            selection = .snippet(snippet.summary.relativePath)
            loadGroupNameDraft(from: nil)
            loadDraft(from: snippet.summary.relativePath)
            lastError = nil
            return snippet
        } catch {
            lastError = FoldclipStore.userFacingErrorMessage(for: error)
            throw error
        }
    }

    public func deleteSnippet(relativePath: String) throws {
        let owningGroupID = snippet(at: relativePath)?.summary.groupId ?? selectedGroupID
        do {
            try store.deleteSnippet(relativePath: relativePath)
            store.refresh()
            if selectedSnippetPath == relativePath {
                if let nextSnippet = snippetsInSelectedGroup.first {
                    selection = .snippet(nextSnippet.summary.relativePath)
                    loadGroupNameDraft(from: nil)
                    loadDraft(from: nextSnippet.summary.relativePath)
                } else if let owningGroupID, let group = groups.first(where: { $0.id == owningGroupID }) {
                    selection = .group(owningGroupID)
                    selectedGroupID = owningGroupID
                    loadDraft(from: nil)
                    loadGroupNameDraft(from: group)
                } else {
                    selection = nil
                    selectedGroupID = nil
                    loadDraft(from: nil)
                    loadGroupNameDraft(from: nil)
                }
            }
            lastError = nil
        } catch {
            lastError = FoldclipStore.userFacingErrorMessage(for: error)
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
            lastError = FoldclipStore.userFacingErrorMessage(for: error)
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

    // MARK: - Selection toolbar actions

    public func toggleSelectedEnabled() throws {
        switch selection {
        case .group(let groupID):
            guard let group = groups.first(where: { $0.id == groupID }) else { return }
            try setGroupEnabled(!group.enabled, groupID: groupID)
        case .snippet(let path):
            guard let snippet = snippet(at: path) else { return }
            try setSnippetEnabled(!snippet.summary.enabled, relativePath: path)
        case nil:
            break
        }
    }

    public func deleteSelected() throws {
        switch selection {
        case .group(let groupID):
            try deleteGroup(groupID: groupID)
        case .snippet(let path):
            try deleteSnippet(relativePath: path)
        case nil:
            break
        }
    }

    // MARK: - Finder & external editor

    public func revealSelectedInFinder() {
        switch selection {
        case .snippet(let path):
            revealInFinder(relativePath: path)
        case .group(let groupID):
            if !Self.isBuiltInUncategorized(groupID),
               let dirURL = store.snippetFileURL(relativePath: groupID) {
                NSWorkspace.shared.activateFileViewerSelecting([dirURL])
            } else if !snippetsInSelectedGroup.isEmpty {
                revealInFinder(relativePath: nil)
            } else if let rootURL = store.syncFolderURL {
                NSWorkspace.shared.activateFileViewerSelecting([rootURL])
            }
        case nil:
            break
        }
    }

    public func openSelectedInExternalEditor() {
        guard case .snippet(let path) = selection else { return }
        openInExternalEditor(relativePath: path)
    }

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
    case builtInGroupReadOnly

    public var errorDescription: String? {
        switch self {
        case .blankTitle: "片段标题不能为空。"
        case .blankName: "分组名称不能为空。"
        case .fileUnavailable: "同步文件夹中找不到该片段文件。"
        case .builtInGroupReadOnly: "内置「未分组」为只读，无法修改或删除。"
        }
    }
}
