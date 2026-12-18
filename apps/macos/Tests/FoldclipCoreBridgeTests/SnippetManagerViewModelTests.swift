import Foundation
import Testing
import FoldclipCoreBridge

@MainActor
@Suite("SnippetManagerViewModel")
struct SnippetManagerViewModelTests {
    private struct Fixture {
        let root: URL
        let folder: URL
        let cache: URL
        let suiteName: String
        let defaults: UserDefaults
        let preferences: LocalPreferencesStore
    }

    private func makeFixture() throws -> Fixture {
        let root = try TestFixtures.makeTemporaryDirectory()
        let folder = root.appendingPathComponent("sync", isDirectory: true)
        let cache = root.appendingPathComponent("cache", isDirectory: true)
        let suite = TestFixtures.makeUserDefaults()
        let preferences = LocalPreferencesStore(defaults: suite.defaults)
        preferences.setCustomSyncFolderPath(folder.path)
        return Fixture(root: root, folder: folder, cache: cache, suiteName: suite.suiteName, defaults: suite.defaults, preferences: preferences)
    }

    private func makeStore(_ fixture: Fixture) throws -> FoldclipStore {
        try FoldclipStore(preferencesStore: fixture.preferences, cacheDirectory: fixture.cache)
    }

    private func cleanUp(_ fixture: Fixture, _ store: FoldclipStore?) {
        store?.shutdown()
        UserDefaults(suiteName: fixture.suiteName)?.removePersistentDomain(forName: fixture.suiteName)
        try? FileManager.default.removeItem(at: fixture.root)
    }

    private func fileData(_ store: FoldclipStore, _ relativePath: String) throws -> String {
        let url = try #require(store.snippetFileURL(relativePath: relativePath))
        return try String(contentsOf: url, encoding: .utf8)
    }

    /// Observation callbacks run in a fresh MainActor task; give them a chance to fire.
    private func settle() async {
        for _ in 0..<50 {
            await Task.yield()
        }
    }

    // MARK: - Groups

    @Test("Groups can be created, renamed, toggled, reordered and deleted")
    func groupLifecycle() throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        let model = SnippetManagerViewModel(store: store, preferencesStore: fixture.preferences)

        #expect(throws: SnippetManagerError.blankName) {
            try model.createGroup(named: "   ")
        }
        let alpha = try model.createGroup(named: "  Alpha  ")
        let beta = try model.createGroup(named: "Beta")
        let gamma = try model.createGroup(named: "Gamma")
        #expect(alpha.name == "Alpha")
        // New groups carry the core's default sort order and tie-break by name.
        #expect(model.groups.map(\.name) == ["Alpha", "Beta", "Gamma"])
        #expect(model.lastError == nil)

        try model.renameGroup(groupID: beta.id, to: "Bravo")
        #expect(model.groups.map(\.name) == ["Alpha", "Bravo", "Gamma"])
        #expect(throws: SnippetManagerError.blankName) {
            try model.renameGroup(groupID: beta.id, to: "")
        }
        #expect(model.groups.first(where: { $0.id == beta.id })?.name == "Bravo")

        try model.setGroupEnabled(false, groupID: beta.id)
        #expect(model.groups.first(where: { $0.id == beta.id })?.enabled == false)
        try model.setGroupEnabled(true, groupID: beta.id)
        #expect(model.groups.first(where: { $0.id == beta.id })?.enabled == true)

        // Moving Alpha down swaps it with Bravo and writes explicit orders for the whole list.
        try model.moveGroup(groupID: alpha.id, by: 1)
        #expect(model.groups.map(\.id) == [beta.id, alpha.id, gamma.id])
        #expect(model.groups.map(\.order) == [0, 1, 2])
        try model.moveGroup(groupID: alpha.id, by: 1)
        #expect(model.groups.map(\.id) == [beta.id, gamma.id, alpha.id])
        #expect(model.groups.map(\.order) == [0, 1, 2])
        // Out-of-range moves are no-ops.
        try model.moveGroup(groupID: alpha.id, by: 1)
        #expect(model.groups.map(\.id) == [beta.id, gamma.id, alpha.id])
        try model.moveGroup(groupID: alpha.id, by: -1)
        #expect(model.groups.map(\.id) == [beta.id, alpha.id, gamma.id])
        try model.moveGroup(groupID: beta.id, by: -1)
        #expect(model.groups.map(\.id) == [beta.id, alpha.id, gamma.id])

        model.selectGroup(alpha.id)
        try model.deleteGroup(groupID: alpha.id)
        #expect(model.groups.map(\.id) == [beta.id, gamma.id])
        #expect(model.selectedGroupID == beta.id)
        #expect(!model.isDirty)
    }

    // MARK: - Snippets

    @Test("Creating, editing, saving, toggling, reordering and deleting snippets keeps disk and store in sync")
    func snippetLifecycle() throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        let model = SnippetManagerViewModel(store: store, preferencesStore: fixture.preferences)
        let group = try model.createGroup(named: "Work")
        model.selectGroup(group.id)

        #expect(throws: SnippetManagerError.blankTitle) {
            try model.createSnippet(inGroup: group.id, title: "  ")
        }
        let first = try model.createSnippet(inGroup: group.id, title: "Greeting")
        #expect(model.selectedGroupID == group.id)
        #expect(model.selectedRelativePath == first.summary.relativePath)
        #expect(model.snippetsInSelectedGroup.map(\.summary.id) == [first.summary.id])
        #expect(!model.isDirty)
        let fileURL = try #require(store.snippetFileURL(relativePath: first.summary.relativePath))
        #expect(FileManager.default.fileExists(atPath: fileURL.path))

        // Edits mark the draft dirty; a blank title cannot be saved and leaves the file untouched.
        let before = try fileData(store, first.summary.relativePath)
        model.setTitle("   ")
        model.setBody("ignored")
        #expect(model.isDirty)
        #expect(!model.canSave)
        #expect(throws: SnippetManagerError.blankTitle) {
            try model.saveDraft()
        }
        #expect(try fileData(store, first.summary.relativePath) == before)

        // A valid title saves through update_snippet → .md on disk, then clears the dirty flag.
        // The file follows the title, so the saved snippet carries the new path.
        let body = "Hello from Foldclip\nLine two\n- item"
        model.setTitle("Greeting v2")
        model.setBody(body)
        #expect(model.canSave)
        let saved = try model.saveDraft()
        #expect(saved?.summary.title == "Greeting v2")
        #expect(!model.isDirty)
        #expect(model.lastError == nil)
        let renamedPath = try #require(saved?.summary.relativePath)
        #expect(renamedPath.hasSuffix("/Greeting v2.md"))
        #expect(model.lastSavedPath == renamedPath)
        #expect(model.draftTitle == "Greeting v2")
        #expect(model.draftBody == body)
        #expect(!FileManager.default.fileExists(atPath: fileURL.path))
        #expect(try fileData(store, renamedPath) == body)
        #expect(store.snippets.first(where: { $0.summary.relativePath == renamedPath })?.body == body)

        // Enable/disable goes through update_snippet.
        try model.setSnippetEnabled(false, relativePath: renamedPath)
        #expect(store.snippets.first(where: { $0.summary.relativePath == renamedPath })?.summary.enabled == false)
        try model.setSnippetEnabled(true, relativePath: renamedPath)
        #expect(store.snippets.first(where: { $0.summary.relativePath == renamedPath })?.summary.enabled == true)

        // Ordering inside the group.
        let second = try model.createSnippet(inGroup: group.id, title: "Second")
        #expect(model.snippetsInSelectedGroup.map(\.summary.relativePath) == [renamedPath, second.summary.relativePath])
        try model.moveSnippet(relativePath: second.summary.relativePath, by: -1)
        #expect(model.snippetsInSelectedGroup.map(\.summary.relativePath) == [second.summary.relativePath, renamedPath])
        try model.moveSnippet(relativePath: second.summary.relativePath, by: -1)
        #expect(model.snippetsInSelectedGroup.map(\.summary.relativePath) == [second.summary.relativePath, renamedPath])

        // Deleting the selected snippet falls back to its sibling and removes the file.
        let secondURL = try #require(store.snippetFileURL(relativePath: second.summary.relativePath))
        model.selectSnippet(relativePath: second.summary.relativePath)
        try model.deleteSnippet(relativePath: second.summary.relativePath)
        #expect(model.snippetsInSelectedGroup.map(\.summary.relativePath) == [renamedPath])
        #expect(model.selectedRelativePath == renamedPath)
        #expect(!FileManager.default.fileExists(atPath: secondURL.path))

        try model.deleteSnippet(relativePath: renamedPath)
        #expect(model.snippetsInSelectedGroup.isEmpty)
        #expect(model.selectedRelativePath == nil)
        #expect(model.selectedSnippet == nil)
    }

    @Test("Switching snippet or group saves the pending draft first; blank titles are reported, not written")
    func switchingSelectionAutoSaves() throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        let model = SnippetManagerViewModel(store: store, preferencesStore: fixture.preferences)
        let work = try model.createGroup(named: "Work")
        let other = try model.createGroup(named: "Other")
        model.selectGroup(work.id)
        let first = try model.createSnippet(inGroup: work.id, title: "First")
        let second = try model.createSnippet(inGroup: work.id, title: "Second")
        model.selectSnippet(relativePath: first.summary.relativePath)

        model.setTitle("First edited")
        model.setBody("autosaved body")
        #expect(model.isDirty)
        model.selectSnippet(relativePath: second.summary.relativePath)
        #expect(!model.isDirty)
        #expect(model.lastError == nil)
        #expect(model.draftTitle == "Second")
        // The autosave renamed the file to follow the new title.
        let editedPath = try #require(store.snippets.first(where: { $0.summary.title == "First edited" })?.summary.relativePath)
        #expect(editedPath.hasSuffix("/First edited.md"))
        #expect(editedPath != first.summary.relativePath)
        #expect(try fileData(store, editedPath).contains("autosaved body"))

        // Selecting back loads the saved values.
        model.selectSnippet(relativePath: editedPath)
        #expect(model.draftTitle == "First edited")
        #expect(model.draftBody == "autosaved body")

        // A dirty draft with a blank title is not written when the selection moves on.
        model.setTitle("   ")
        model.setBody("never written")
        model.selectGroup(other.id)
        #expect(model.lastError != nil)
        #expect(try fileData(store, editedPath).contains("autosaved body"))
        #expect(!(try fileData(store, editedPath).contains("never written")))
        #expect(store.snippets.first(where: { $0.summary.relativePath == editedPath })?.summary.title == "First edited")

        // Moving between groups with a valid draft autosaves too.
        model.selectSnippet(relativePath: second.summary.relativePath)
        model.setBody("second edited")
        model.selectGroup(other.id)
        #expect(model.lastError == nil)
        #expect(try fileData(store, second.summary.relativePath).contains("second edited"))
    }

    @Test("Monospace editor preference persists without marking the draft dirty")
    func monospacePreference() throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        let model = SnippetManagerViewModel(store: store, preferencesStore: fixture.preferences)
        #expect(!model.usesMonospaceEditor)
        model.setUsesMonospaceEditor(true)
        #expect(model.usesMonospaceEditor)
        #expect(fixture.preferences.preferences.snippetEditorUsesMonospace)
        #expect(!model.isDirty)
        let reloaded = LocalPreferencesStore(defaults: fixture.defaults)
        #expect(reloaded.preferences.snippetEditorUsesMonospace)
        model.setUsesMonospaceEditor(false)
        #expect(!model.usesMonospaceEditor)
    }

    // MARK: - SnippetsChanged (store reload from another device / Reconcile)

    @Test("A store reload refreshes groups and reloads an unedited selection; a pending draft is preserved")
    func externalChangesRefreshAndPreserveDraft() async throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        let model = SnippetManagerViewModel(store: store, preferencesStore: fixture.preferences)
        let work = try model.createGroup(named: "Work")
        model.selectGroup(work.id)
        let first = try model.createSnippet(inGroup: work.id, title: "First")
        model.selectSnippet(relativePath: first.summary.relativePath)

        // Another device adds a group and edits the selected snippet's body. (A title change
        // would rename the file; the selection would then fall back like for any vanished file.)
        let synced = try store.createSnippetGroup(CreateSnippetGroupRequest(name: "Synced", order: nil, enabled: true))
        _ = try store.updateSnippet(
            relativePath: first.summary.relativePath,
            request: UpdateSnippetRequest(title: nil, body: "remote body", order: .keep, enabled: nil)
        )
        store.refresh()
        await settle()
        #expect(model.groups.map(\.id).contains(synced.id))
        #expect(model.selectedRelativePath == first.summary.relativePath)
        #expect(model.draftTitle == "First")
        #expect(model.draftBody == "remote body")
        #expect(!model.isDirty)

        // Local pending edits are never overwritten by a reload.
        model.setBody("local unsaved draft")
        #expect(model.isDirty)
        _ = try store.updateSnippet(
            relativePath: first.summary.relativePath,
            request: UpdateSnippetRequest(title: nil, body: "remote body 2", order: .keep, enabled: nil)
        )
        store.refresh()
        await settle()
        #expect(model.draftBody == "local unsaved draft")
        #expect(model.isDirty)

        // Saving after the external change wins with the local draft.
        try model.saveDraft()
        #expect(store.snippets.first(where: { $0.summary.relativePath == first.summary.relativePath })?.body == "local unsaved draft")
        #expect(!model.isDirty)

        // Another device deletes the selected snippet → the selection clears (group has no others).
        try store.deleteSnippet(relativePath: first.summary.relativePath)
        store.refresh()
        await settle()
        #expect(model.selectedRelativePath == nil)
        #expect(model.selectedSnippet == nil)
        #expect(model.draftTitle == "")

        // Another device deletes the selected group → selection falls back or clears.
        try store.deleteSnippetGroup(groupId: work.id)
        store.refresh()
        await settle()
        #expect(!model.groups.map(\.id).contains(work.id))
        #expect(model.selectedGroupID != work.id)
    }

    @Test("A group selection stays on group detail when a new snippet arrives via sync")
    func externalNewSnippetKeepsGroupDetailAndRefreshesCount() async throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        let model = SnippetManagerViewModel(store: store, preferencesStore: fixture.preferences)
        let group = try model.createGroup(named: "Work")
        model.selectGroup(group.id)
        #expect(model.selection == .group(group.id))
        #expect(model.selectedSnippet == nil)

        // Simulate the Sync Folder gaining a snippet while the group detail is open.
        _ = try store.createSnippet(CreateSnippetRequest(groupId: group.id, title: "From sync", body: "external body", order: nil, enabled: true))
        store.refresh()
        await settle()
        #expect(model.selection == .group(group.id))
        #expect(model.selectedSnippet == nil)
        #expect(model.snippetsInSelectedGroup.map(\.summary.title) == ["From sync"])
        #expect(model.selectedGroup?.snippetCount == 1)
    }

    @Test("Selecting a group opens group detail and supports inline rename with blank-name guard")
    func groupDetailInlineRename() throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        let model = SnippetManagerViewModel(store: store, preferencesStore: fixture.preferences)

        let work = try model.createGroup(named: "Work")
        let other = try model.createGroup(named: "Other")
        _ = try model.createSnippet(inGroup: work.id, title: "Greeting")

        model.selectGroup(work.id)
        #expect(model.selection == .group(work.id))
        #expect(model.selectedGroupID == work.id)
        #expect(model.selectedSnippetPath == nil)
        #expect(model.draftGroupName == "Work")
        #expect(!model.isGroupNameDirty)
        #expect(!model.canSaveGroupName)

        // Blank name is rejected and does not overwrite disk metadata.
        model.setGroupName("   ")
        #expect(model.isGroupNameDirty)
        #expect(!model.canSaveGroupName)
        #expect(throws: SnippetManagerError.blankName) {
            try model.saveGroupName()
        }
        #expect(model.groups.first(where: { $0.id == work.id })?.name == "Work")

        // Valid name saves and preserves dirName.
        model.setGroupName("  Work Renamed  ")
        #expect(model.canSaveGroupName)
        try model.saveGroupName()
        let updated = try #require(model.groups.first(where: { $0.id == work.id }))
        #expect(updated.name == "Work Renamed")
        #expect(updated.dirName == work.dirName)
        #expect(model.draftGroupName == "Work Renamed")
        #expect(!model.isGroupNameDirty)
        #expect(model.lastSavedGroupID == work.id)

        // Pending inline group rename autosaves when switching selection.
        model.setGroupName("Work Autosaved")
        model.selectGroup(other.id)
        #expect(model.lastError == nil)
        #expect(model.groups.first(where: { $0.id == work.id })?.name == "Work Autosaved")
        #expect(model.selection == .group(other.id))
        #expect(model.draftGroupName == "Other")
    }

    @Test("Quick snippet creation creates 默认片段 when no groups exist and reuses selected group otherwise")
    func quickSnippetCreation() throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        let model = SnippetManagerViewModel(store: store, preferencesStore: fixture.preferences)

        #expect(model.groups.isEmpty)
        #expect(model.titleFocusRequestID == 0)

        let first = try model.createQuickSnippet()
        #expect(model.groups.count == 1)
        let defaultGroup = try #require(model.groups.first)
        #expect(defaultGroup.name == "默认片段")
        #expect(first.summary.title == "未命名片段")
        #expect(first.summary.groupId == defaultGroup.id)
        #expect(model.selection == .snippet(first.summary.relativePath))
        #expect(model.draftTitle == "未命名片段")
        #expect(model.titleFocusRequestID == 1)

        // When another group is selected, createQuickSnippet adds directly to it without creating another default group.
        let work = try model.createGroup(named: "Work")
        model.selectGroup(work.id)
        let second = try model.createQuickSnippet()
        #expect(model.groups.count == 2)
        #expect(second.summary.groupId == work.id)
        #expect(second.summary.title == "未命名片段")
        #expect(model.selection == .snippet(second.summary.relativePath))
        #expect(model.titleFocusRequestID == 2)
    }

    @Test("Saving a real title over a quick-created placeholder renames the file and keeps the editor on it")
    func placeholderRenameKeepsSelection() async throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        let model = SnippetManagerViewModel(store: store, preferencesStore: fixture.preferences)

        let created = try model.createQuickSnippet()
        let groupID = created.summary.groupId
        let placeholderPath = created.summary.relativePath
        #expect(placeholderPath.hasSuffix("/未命名片段.md"))
        #expect(model.selection == .snippet(placeholderPath))

        model.setTitle("理解问题1")
        model.setBody("first line\n")
        let saved = try model.saveDraft()
        let renamedPath = try #require(saved?.summary.relativePath)
        #expect(renamedPath.hasSuffix("/理解问题1.md"))
        #expect(renamedPath != placeholderPath)
        // Selection follows the rename at once: the editor is neither cleared nor left on a vanished file.
        #expect(model.selection == .snippet(renamedPath))
        #expect(model.selectedRelativePath == renamedPath)
        #expect(model.selectedGroupID == groupID)
        #expect(model.draftTitle == "理解问题1")
        #expect(model.draftBody == "first line\n")
        #expect(!model.isDirty)
        #expect(model.lastSavedPath == renamedPath)
        #expect(model.lastError == nil)
        #expect(model.canRevealInFinder)
        #expect(model.canOpenInExternalEditor)
        #expect(model.snippetsInSelectedGroup.map(\.summary.relativePath) == [renamedPath])
        #expect(try fileData(store, renamedPath) == "first line\n")
        let oldURL = try #require(store.snippetFileURL(relativePath: placeholderPath))
        #expect(!FileManager.default.fileExists(atPath: oldURL.path))

        // The reload the store schedules after a write must not drop the renamed snippet either.
        await settle()
        #expect(model.selection == .snippet(renamedPath))
        #expect(model.draftTitle == "理解问题1")
        #expect(model.draftBody == "first line\n")
        #expect(!model.isDirty)
        #expect(model.canRevealInFinder)

        // Later saves land on the renamed file, and a body-only save keeps the new name.
        model.setBody("second line\n")
        _ = try model.saveDraft()
        #expect(model.selectedRelativePath == renamedPath)
        #expect(model.selection == .snippet(renamedPath))
        #expect(try fileData(store, renamedPath) == "second line\n")
        #expect(!FileManager.default.fileExists(atPath: oldURL.path))
    }

    @Test("Built-in __uncategorized__ displays as 未分组 and enforces read-only protection")
    func builtInUncategorizedProtection() throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        let model = SnippetManagerViewModel(store: store, preferencesStore: fixture.preferences)

        // Create a snippet directly in the built-in uncategorized group.
        _ = try model.createSnippet(inGroup: SnippetManagerViewModel.uncategorizedGroupID, title: "Loose")
        let builtIn = try #require(model.groups.first { $0.id == SnippetManagerViewModel.uncategorizedGroupID })

        #expect(SnippetManagerViewModel.isBuiltInUncategorized(builtIn.id))
        #expect(SnippetManagerViewModel.displayName(for: builtIn) == "未分组")
        #expect(model.relativeDirectoryPath(for: builtIn) == "snippets")

        let work = try model.createGroup(named: "Work")
        #expect(model.relativeDirectoryPath(for: work) == work.id)

        model.selectGroup(builtIn.id)
        #expect(model.draftGroupName == "未分组")
        #expect(!model.isGroupNameDirty)
        #expect(!model.canToggleSelectedEnabled)
        #expect(!model.canDeleteSelected)

        #expect(throws: SnippetManagerError.builtInGroupReadOnly) {
            try model.renameGroup(groupID: builtIn.id, to: "Other")
        }
        #expect(throws: SnippetManagerError.builtInGroupReadOnly) {
            try model.setGroupEnabled(false, groupID: builtIn.id)
        }
        #expect(throws: SnippetManagerError.builtInGroupReadOnly) {
            try model.deleteGroup(groupID: builtIn.id)
        }
    }

    @Test("Toolbar state and actions operate uniformly across group and snippet selections")
    func toolbarSelectionActions() throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        let model = SnippetManagerViewModel(store: store, preferencesStore: fixture.preferences)

        // Nothing selected
        #expect(!model.canToggleSelectedEnabled)
        #expect(!model.canDeleteSelected)
        #expect(!model.canRevealInFinder)
        #expect(!model.canOpenInExternalEditor)

        let work = try model.createGroup(named: "Work")
        let snippet = try model.createSnippet(inGroup: work.id, title: "Greeting")

        // Snippet selected
        #expect(model.selection == .snippet(snippet.summary.relativePath))
        #expect(model.canToggleSelectedEnabled)
        #expect(model.isSelectedEnabled)
        #expect(model.canDeleteSelected)
        #expect(model.canRevealInFinder)
        #expect(model.canOpenInExternalEditor)

        try model.toggleSelectedEnabled()
        #expect(!model.isSelectedEnabled)
        #expect(model.selectedSnippet?.summary.enabled == false)

        // Deleting the only snippet falls back to its owning group's detail view.
        try model.deleteSelected()
        #expect(model.selection == .group(work.id))
        #expect(model.selectedSnippet == nil)
        #expect(model.canToggleSelectedEnabled)
        #expect(model.isSelectedEnabled)
        #expect(model.canDeleteSelected)
        #expect(model.canRevealInFinder)
        #expect(!model.canOpenInExternalEditor)

        try model.toggleSelectedEnabled()
        #expect(!model.isSelectedEnabled)
        #expect(model.selectedGroup?.enabled == false)

        try model.deleteSelected()
        #expect(!model.groups.contains(where: { $0.id == work.id }))
        #expect(model.selection == nil)
    }

    @Test("Deleting a group with dirty drafts clears selection cleanly without stale errors, and quick-create preserves auto-save errors")
    func deleteDirtyGroupAndQuickCreateSaveErrorPreservation() throws {
        let fixture = try makeFixture()
        let store = try makeStore(fixture)
        defer { cleanUp(fixture, store) }
        let model = SnippetManagerViewModel(store: store, preferencesStore: fixture.preferences)

        let alpha = try model.createGroup(named: "Alpha")
        let beta = try model.createGroup(named: "Beta")
        model.selectGroup(alpha.id)
        model.setGroupName("Alpha Dirty")
        #expect(model.isGroupNameDirty)

        try model.deleteGroup(groupID: alpha.id)
        #expect(model.lastError == nil)
        #expect(model.selection == .group(beta.id))
        #expect(!model.isGroupNameDirty)

        // Blank group name auto-save failure should remain visible after creating a quick snippet.
        model.setGroupName("   ")
        let created = try model.createQuickSnippet()
        #expect(created.summary.title == "未命名片段")
        #expect(model.selection == .snippet(created.summary.relativePath))
        #expect(model.lastError == SnippetManagerError.blankName.errorDescription)
    }
}
