import AppKit
import SwiftUI

/// Window-local state of the Snippet Manager: sidebar expansion and the pending rename/create
/// prompts. Owned by the window controller so it survives view re-renders.
@MainActor
@Observable
final class SnippetManagerViewDraft {
    var expandedGroups: Set<String> = []
    var renameTarget: RenameTarget?
    var nameText = ""
    var isCreatingGroup = false
    var isCreatingSnippet = false

    enum RenameTarget: Identifiable, Equatable {
        case group(String)

        var id: String {
            switch self {
            case .group(let id): "group:\(id)"
            }
        }
    }
}

/// Two-pane Snippet Manager: groups and snippets on the left, the plain-text editor on the right.
struct SnippetManagerView: View {
    @Bindable var model: SnippetManagerViewModel
    @Bindable var draft: SnippetManagerViewDraft
    @FocusState private var isEditorFocused: Bool

    var body: some View {
        HSplitView {
            sidebar
                .frame(minWidth: 260, idealWidth: 300, maxWidth: 420)
            editor
                .frame(minWidth: 360, maxWidth: .infinity, maxHeight: .infinity)
        }
        .frame(minWidth: 680, minHeight: 420)
        .toolbar {
            ToolbarItemGroup(placement: .primaryAction) {
                Button {
                    draft.nameText = ""
                    draft.isCreatingGroup = true
                } label: {
                    Label("New Group", systemImage: "folder.badge.plus")
                }
                .help("Create a Snippet Group")
                Button {
                    draft.nameText = ""
                    draft.isCreatingSnippet = true
                } label: {
                    Label("New Snippet", systemImage: "doc.badge.plus")
                }
                .disabled(model.selectedGroup == nil)
                .help("Create a Snippet in the selected group")
            }
        }
        .alert("New Group", isPresented: $draft.isCreatingGroup) {
            TextField("Name", text: $draft.nameText)
            Button("Create") {
                perform { try model.createGroup(named: draft.nameText) }
            }
            Button("Cancel", role: .cancel) {}
        }
        .alert("New Snippet", isPresented: $draft.isCreatingSnippet) {
            TextField("Title", text: $draft.nameText)
            Button("Create") {
                guard let groupID = model.selectedGroupID else { return }
                perform { try model.createSnippet(inGroup: groupID, title: draft.nameText) }
            }
            Button("Cancel", role: .cancel) {}
        }
        .alert("Rename Group", isPresented: renameBinding) {
            TextField("Name", text: $draft.nameText)
            Button("Rename") {
                guard case .group(let groupID)? = draft.renameTarget else { return }
                perform { try model.renameGroup(groupID: groupID, to: draft.nameText) }
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Group names are display names; the folder inside the Sync Folder keeps its path.")
        }
        .onAppear {
            if model.selectedGroupID == nil {
                model.selectGroup(model.groups.first?.id)
            }
            if draft.expandedGroups.isEmpty, let selected = model.selectedGroupID {
                draft.expandedGroups = [selected]
            }
        }
        .onChange(of: isEditorFocused) { _, focused in
            if !focused {
                model.saveDraftIfNeeded()
            }
        }
    }

    private var renameBinding: Binding<Bool> {
        Binding(
            get: { draft.renameTarget != nil },
            set: { if !$0 { draft.renameTarget = nil } }
        )
    }

    // MARK: - Sidebar

    private var sidebar: some View {
        VStack(spacing: 0) {
            List(selection: Binding(
                get: { model.selectedSnippetPath },
                set: { model.selectSnippet(relativePath: $0) }
            )) {
                ForEach(model.groups, id: \.id) { group in
                    DisclosureGroup(isExpanded: Binding(
                        get: { draft.expandedGroups.contains(group.id) },
                        set: {
                            draft.expandedGroups = $0
                                ? draft.expandedGroups.union([group.id])
                                : draft.expandedGroups.subtracting([group.id])
                        }
                    )) {
                        ForEach(model.store.snippets.filter { $0.summary.groupId == group.id }, id: \.summary.relativePath) { snippet in
                            SnippetRow(
                                title: snippet.summary.title,
                                isEnabled: snippet.summary.enabled,
                                hasConflict: snippet.summary.hasConflict
                            )
                            .tag(String?.some(snippet.summary.relativePath))
                            .contextMenu {
                                snippetContextMenu(snippet)
                            }
                        }
                    } label: {
                        GroupRow(
                            name: group.name,
                            isEnabled: group.enabled,
                            count: group.snippetCount,
                            canEdit: group.id != SnippetManagerViewModel.uncategorizedGroupID,
                            onSelect: { model.selectGroup(group.id) },
                            onToggle: { enabled in perform { try model.setGroupEnabled(enabled, groupID: group.id) } }
                        )
                        .contextMenu {
                            groupContextMenu(group)
                        }
                    }
                    .id(group.id)
                }
            }
            .listStyle(.sidebar)
            Divider()
            HStack {
                Button {
                    model.revealInFinder(relativePath: nil)
                } label: {
                    Label("Finder", systemImage: "folder")
                }
                .help("Reveal the selected group's Snippets in Finder")
                .disabled(model.selectedGroup == nil)
                Button {
                    guard let path = model.selectedSnippetPath else { return }
                    model.openInExternalEditor(relativePath: path)
                } label: {
                    Label("External Editor", systemImage: "arrow.up.forward.app")
                }
                .help("Open the selected Snippet file in the default editor")
                .disabled(model.selectedSnippetPath == nil)
                Spacer()
            }
            .controlSize(.small)
            .padding(8)
        }
    }

    @ViewBuilder
    private func groupContextMenu(_ group: SnippetGroup) -> some View {
        let isUncategorized = group.id == SnippetManagerViewModel.uncategorizedGroupID
        Button("Rename…") {
            draft.nameText = group.name
            draft.renameTarget = .group(group.id)
        }
        .disabled(isUncategorized)
        Button("Move Up") { perform { try model.moveGroup(groupID: group.id, by: -1) } }
            .disabled(isUncategorized)
        Button("Move Down") { perform { try model.moveGroup(groupID: group.id, by: 1) } }
            .disabled(isUncategorized)
        Divider()
        Button(group.enabled ? "Disable" : "Enable") {
            perform { try model.setGroupEnabled(!group.enabled, groupID: group.id) }
        }
        .disabled(isUncategorized)
        Divider()
        Button("Delete…", role: .destructive) {
            perform { try model.deleteGroup(groupID: group.id) }
        }
        .disabled(isUncategorized)
    }

    @ViewBuilder
    private func snippetContextMenu(_ snippet: Snippet) -> some View {
        let path = snippet.summary.relativePath
        Button("Move Up") { perform { try model.moveSnippet(relativePath: path, by: -1) } }
        Button("Move Down") { perform { try model.moveSnippet(relativePath: path, by: 1) } }
        Divider()
        Button(snippet.summary.enabled ? "Disable" : "Enable") {
            perform { try model.setSnippetEnabled(!snippet.summary.enabled, relativePath: path) }
        }
        Divider()
        Button("Delete", role: .destructive) {
            perform { try model.deleteSnippet(relativePath: path) }
        }
    }

    // MARK: - Editor

    private var editor: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let snippet = model.selectedSnippet, let group = model.selectedGroup {
                HStack(alignment: .firstTextBaseline) {
                    TextField("Title", text: Binding(
                        get: { model.draftTitle },
                        set: { model.setTitle($0) }
                    ))
                    .textFieldStyle(.roundedBorder)
                    .font(.title3.weight(.semibold))
                    .accessibilityIdentifier("snippetTitle")
                    Text(group.name)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                    Spacer()
                    Text(snippet.summary.relativePath)
                        .font(.caption)
                        .monospaced()
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .textSelection(.enabled)
                        .help("Path inside the Sync Folder")
                }
                HStack {
                    Toggle(
                        "Monospace",
                        isOn: Binding(
                            get: { model.usesMonospaceEditor },
                            set: { model.setUsesMonospaceEditor($0) }
                        )
                    )
                    .controlSize(.small)
                    Toggle(
                        "Enabled",
                        isOn: Binding(
                            get: { snippet.summary.enabled },
                            set: { enabled in
                                perform { try model.setSnippetEnabled(enabled, relativePath: snippet.summary.relativePath) }
                            }
                        )
                    )
                    .controlSize(.small)
                    Spacer()
                    if model.isDirty {
                        Text(model.canSave ? "Edited — not saved yet" : "A title is required")
                            .font(.caption)
                            .foregroundStyle(model.canSave ? .orange : .red)
                    } else if model.lastSavedPath == snippet.summary.relativePath {
                        Text("Saved")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                    Button("Save") { perform { try model.saveDraft() } }
                        .keyboardShortcut("s", modifiers: .command)
                        .disabled(!model.canSave)
                }
                TextEditor(text: Binding(
                    get: { model.draftBody },
                    set: { model.setBody($0) }
                ))
                .font(model.usesMonospaceEditor ? Font.system(.body, design: .monospaced) : Font.body)
                .focused($isEditorFocused)
                .accessibilityIdentifier("snippetBody")
                Text("Saved as plain Markdown with ⌘S, when the editor loses focus and when you select another Snippet.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            } else {
                ContentUnavailableView(
                    "No Snippet Selected",
                    systemImage: "doc.text",
                    description: Text("Pick a Snippet on the left, or add one with “New Snippet” in the toolbar.")
                )
            }
            if let error = model.lastError {
                Label(error, systemImage: "exclamationmark.triangle")
                    .font(.callout)
                    .foregroundStyle(.red)
                    .textSelection(.enabled)
            }
        }
        .padding(12)
        .background(Color(nsColor: .textBackgroundColor))
    }

    private func perform(_ operation: () throws -> Void) {
        do {
            try operation()
        } catch {
            model.lastError = error.localizedDescription
        }
    }
}

private struct GroupRow: View {
    let name: String
    let isEnabled: Bool
    let count: UInt32
    let canEdit: Bool
    let onSelect: () -> Void
    let onToggle: (Bool) -> Void

    var body: some View {
        HStack(spacing: 6) {
            Toggle(
                "Enabled",
                isOn: Binding(get: { isEnabled }, set: onToggle)
            )
            .toggleStyle(.checkbox)
            .labelsHidden()
            .disabled(!canEdit)
            .help(canEdit ? "Include this group's Snippets in expansion and search" : "The built-in group is always enabled")
            Text(name)
                .fontWeight(.medium)
                .contentShape(Rectangle())
                .onTapGesture(perform: onSelect)
            Text("\(count)")
                .font(.caption)
                .foregroundStyle(.secondary)
                .padding(.horizontal, 6)
                .background(Capsule().fill(.quaternary))
        }
    }
}

private struct SnippetRow: View {
    let title: String
    let isEnabled: Bool
    let hasConflict: Bool

    var body: some View {
        HStack(spacing: 4) {
            Text(title)
            if hasConflict {
                Image(systemName: "exclamationmark.triangle.fill")
                    .foregroundStyle(.orange)
                    .help("Sync conflict")
            }
            if !isEnabled {
                Image(systemName: "pause.circle")
                    .foregroundStyle(.secondary)
                    .help("Disabled")
            }
        }
    }
}
