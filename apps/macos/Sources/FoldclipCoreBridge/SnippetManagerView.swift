import AppKit
import SwiftUI

/// Window-local UI state of the Snippet Manager: sidebar expansion and lightweight group
/// creation dialog state. Owned by the window controller so it survives view re-renders.
@MainActor
@Observable
final class SnippetManagerViewDraft {
    var expandedGroups: Set<String> = []
    var nameText = ""
    var isCreatingGroup = false
}

/// Compact two-pane Snippet Manager: group/snippet sidebar on the left, unified group detail
/// or plain-text snippet editor on the right.
struct SnippetManagerView: View {
    @Bindable var model: SnippetManagerViewModel
    @Bindable var draft: SnippetManagerViewDraft
    @FocusState private var isTitleFocused: Bool
    @FocusState private var isEditorFocused: Bool
    @FocusState private var isGroupNameFocused: Bool

    var body: some View {
        NavigationSplitView {
            sidebar
                .navigationSplitViewColumnWidth(min: 200, ideal: 230, max: 280)
        } detail: {
            detailPane
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                .background(Color(nsColor: .windowBackgroundColor))
        }
        .navigationSplitViewStyle(.balanced)
        .toolbar(removing: .sidebarToggle)
        .frame(minWidth: 680, minHeight: 440)
        .toolbar {
            toolbarContent
        }
        .alert("新建分组", isPresented: $draft.isCreatingGroup) {
            TextField("分组名称", text: $draft.nameText)
            Button("创建") {
                perform {
                    let group = try model.createGroup(named: draft.nameText)
                    draft.expandedGroups.insert(group.id)
                    model.selectGroup(group.id)
                }
            }
            Button("取消", role: .cancel) {}
        } message: {
            Text("请输入新片段分组的显示名称。")
        }
        .onAppear {
            if model.selection == nil {
                model.selectGroup(model.groups.first?.id)
            }
            if draft.expandedGroups.isEmpty, let selected = model.selectedGroupID {
                draft.expandedGroups = [selected]
            }
        }
        .onChange(of: isTitleFocused) { _, focused in
            if !focused {
                model.saveDraftIfNeeded()
            }
        }
        .onChange(of: isEditorFocused) { _, focused in
            if !focused {
                model.saveDraftIfNeeded()
            }
        }
        .onChange(of: isGroupNameFocused) { _, focused in
            if !focused {
                model.saveGroupNameIfNeeded()
            }
        }
        .onChange(of: model.titleFocusRequestID) { _, _ in
            focusSnippetTitle()
        }
    }

    // MARK: - Toolbar

    @ToolbarContentBuilder
    private var toolbarContent: some ToolbarContent {
        ToolbarItemGroup(placement: .primaryAction) {
            Button {
                createQuickSnippet()
            } label: {
                Label("新建片段", systemImage: "doc.badge.plus")
                    .labelStyle(.titleAndIcon)
            }
            .help("直接新建片段（无分组时自动创建「默认片段」）")

            Button {
                draft.nameText = ""
                draft.isCreatingGroup = true
            } label: {
                Label("新建分组", systemImage: "folder.badge.plus")
                    .labelStyle(.titleAndIcon)
            }
            .help("新建片段分组")
        }

        ToolbarItemGroup(placement: .automatic) {
            Button {
                perform { try model.toggleSelectedEnabled() }
            } label: {
                Label(
                    model.isSelectedEnabled ? "禁用" : "启用",
                    systemImage: model.isSelectedEnabled ? "pause.circle" : "play.circle"
                )
                .labelStyle(.titleAndIcon)
            }
            .disabled(!model.canToggleSelectedEnabled)
            .help(model.isSelectedEnabled ? "禁用所选分组或片段" : "启用所选分组或片段")

            Button {
                perform { try model.deleteSelected() }
            } label: {
                Label("删除", systemImage: "trash")
                    .labelStyle(.titleAndIcon)
            }
            .disabled(!model.canDeleteSelected)
            .help("删除所选分组或片段")

            Button {
                model.revealSelectedInFinder()
            } label: {
                Label("在 Finder 中打开", systemImage: "folder")
                    .labelStyle(.titleAndIcon)
            }
            .disabled(!model.canRevealInFinder)
            .help("在 Finder 中显示所选分组或片段")

            Button {
                model.openSelectedInExternalEditor()
            } label: {
                Label("外部编辑器", systemImage: "arrow.up.forward.app")
                    .labelStyle(.titleAndIcon)
            }
            .disabled(!model.canOpenInExternalEditor)
            .help("使用默认编辑器打开所选片段")
        }
    }

    // MARK: - Sidebar

    private var sidebar: some View {
        List(selection: Binding(
            get: { model.selection },
            set: { model.select($0) }
        )) {
            ForEach(model.groups, id: \.id) { group in
                DisclosureGroup(isExpanded: Binding(
                    get: { draft.expandedGroups.contains(group.id) },
                    set: { isExpanded in
                        draft.expandedGroups = isExpanded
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
                        .tag(SnippetManagerViewModel.Selection.snippet(snippet.summary.relativePath))
                        .contextMenu {
                            snippetContextMenu(snippet)
                        }
                    }
                } label: {
                    GroupRow(
                        name: SnippetManagerViewModel.displayName(for: group),
                        isBuiltIn: SnippetManagerViewModel.isBuiltInUncategorized(group.id),
                        isEnabled: group.enabled,
                        count: group.snippetCount
                    )
                    .contextMenu {
                        groupContextMenu(group)
                    }
                }
                .tag(SnippetManagerViewModel.Selection.group(group.id))
            }
        }
        .listStyle(.sidebar)
    }

    @ViewBuilder
    private func groupContextMenu(_ group: SnippetGroup) -> some View {
        let isBuiltIn = SnippetManagerViewModel.isBuiltInUncategorized(group.id)
        Button("在此分组新建片段") {
            createQuickSnippet(inGroup: group.id)
        }
        Divider()
        Button("上移") { perform { try model.moveGroup(groupID: group.id, by: -1) } }
            .disabled(isBuiltIn)
        Button("下移") { perform { try model.moveGroup(groupID: group.id, by: 1) } }
            .disabled(isBuiltIn)
        Divider()
        Button(group.enabled ? "禁用" : "启用") {
            perform { try model.setGroupEnabled(!group.enabled, groupID: group.id) }
        }
        .disabled(isBuiltIn)
        Divider()
        Button("删除…", role: .destructive) {
            perform { try model.deleteGroup(groupID: group.id) }
        }
        .disabled(isBuiltIn)
    }

    @ViewBuilder
    private func snippetContextMenu(_ snippet: Snippet) -> some View {
        let path = snippet.summary.relativePath
        Button("上移") { perform { try model.moveSnippet(relativePath: path, by: -1) } }
        Button("下移") { perform { try model.moveSnippet(relativePath: path, by: 1) } }
        Divider()
        Button(snippet.summary.enabled ? "禁用" : "启用") {
            perform { try model.setSnippetEnabled(!snippet.summary.enabled, relativePath: path) }
        }
        Divider()
        Button("在 Finder 中打开") {
            model.revealInFinder(relativePath: path)
        }
        Button("外部编辑器") {
            model.openInExternalEditor(relativePath: path)
        }
        Divider()
        Button("删除", role: .destructive) {
            perform { try model.deleteSnippet(relativePath: path) }
        }
    }

    // MARK: - Detail Pane

    private var detailPane: some View {
        VStack(alignment: .leading, spacing: 0) {
            Group {
                switch model.selection {
                case .snippet:
                    if let snippet = model.selectedSnippet, let group = model.selectedGroup {
                        snippetEditor(snippet: snippet, group: group)
                    } else {
                        emptyState
                    }
                case .group:
                    if let group = model.selectedGroup {
                        groupDetail(group: group)
                    } else {
                        emptyState
                    }
                case nil:
                    emptyState
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)

            if let error = model.lastError {
                Divider()
                Label(error, systemImage: "exclamationmark.triangle")
                    .font(.callout)
                    .foregroundStyle(.red)
                    .textSelection(.enabled)
                    .padding(.horizontal, FoldclipTheme.Spacing.lg)
                    .padding(.vertical, FoldclipTheme.Spacing.sm)
            }
        }
    }

    private func groupDetail(group: SnippetGroup) -> some View {
        let isBuiltIn = SnippetManagerViewModel.isBuiltInUncategorized(group.id)
        let relativeDir = model.relativeDirectoryPath(for: group)

        return ScrollView {
            VStack(alignment: .leading, spacing: FoldclipTheme.Spacing.lg) {
                HStack(spacing: FoldclipTheme.Spacing.md) {
                    Image(systemName: isBuiltIn ? "tray" : "folder")
                        .font(.system(size: 28))
                        .foregroundStyle(group.enabled ? AnyShapeStyle(.tint) : AnyShapeStyle(.secondary))

                    VStack(alignment: .leading, spacing: FoldclipTheme.Spacing.xs) {
                        HStack(spacing: FoldclipTheme.Spacing.sm) {
                            Text(SnippetManagerViewModel.displayName(for: group))
                                .font(.title2.weight(.semibold))
                            if isBuiltIn {
                                statusBadge("内置只读", tint: .secondary)
                            } else if !group.enabled {
                                statusBadge("已禁用", tint: .orange)
                            }
                        }
                        HStack(spacing: FoldclipTheme.Spacing.md) {
                            Text(relativeDir)
                                .font(.caption)
                                .monospaced()
                                .foregroundStyle(.secondary)
                                .textSelection(.enabled)
                            Text("·")
                                .foregroundStyle(.tertiary)
                            Text("\(group.snippetCount) 条片段")
                                .font(.caption)
                                .monospacedDigit()
                                .foregroundStyle(.secondary)
                        }
                    }
                    Spacer()
                }

                Divider()

                if isBuiltIn {
                    Label {
                        Text("内置「未分组」用于收纳直接放置在片段根目录下的片段。其显示名称、排序与启用状态受只读保护，无法修改或删除。")
                            .font(.callout)
                            .foregroundStyle(.secondary)
                    } icon: {
                        Image(systemName: "lock")
                            .foregroundStyle(.secondary)
                    }
                } else {
                    VStack(alignment: .leading, spacing: FoldclipTheme.Spacing.md) {
                        VStack(alignment: .leading, spacing: FoldclipTheme.Spacing.xs) {
                            HStack {
                                Text("分组名称")
                                    .font(.headline)
                                Spacer()
                                groupRenameStatus(for: group)
                            }
                            TextField(
                                "输入分组名称",
                                text: Binding(
                                    get: { model.draftGroupName },
                                    set: { model.setGroupName($0) }
                                )
                            )
                            .textFieldStyle(.roundedBorder)
                            .focused($isGroupNameFocused)
                            .onSubmit {
                                perform { try model.saveGroupName() }
                            }
                            .accessibilityIdentifier("groupNameField")

                            Text("仅修改显示名称，不会更改同步文件夹中的磁盘目录名（\(relativeDir)）。")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }

                        Toggle(
                            "启用此分组",
                            isOn: Binding(
                                get: { group.enabled },
                                set: { enabled in
                                    perform { try model.setGroupEnabled(enabled, groupID: group.id) }
                                }
                            )
                        )
                        Text("停用后，该分组内的片段将不会出现在悬浮面板和搜索结果中。")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }

                Divider()

                HStack(spacing: FoldclipTheme.Spacing.sm) {
                    Button {
                        createQuickSnippet(inGroup: group.id)
                    } label: {
                        Label("在此分组新建片段", systemImage: "doc.badge.plus")
                    }
                    .buttonStyle(.borderedProminent)

                    Button {
                        model.revealSelectedInFinder()
                    } label: {
                        Label("在 Finder 中打开", systemImage: "folder")
                    }
                    .disabled(!model.canRevealInFinder)
                }
            }
            .padding(FoldclipTheme.Spacing.xl)
        }
    }

    @ViewBuilder
    private func groupRenameStatus(for group: SnippetGroup) -> some View {
        if model.isGroupNameDirty {
            Text(model.canSaveGroupName ? "按回车或失焦自动保存" : "分组名称不能为空")
                .font(.caption)
                .foregroundStyle(model.canSaveGroupName ? .orange : .red)
        } else if model.lastSavedGroupID == group.id {
            Text("已保存")
                .font(.caption)
                .foregroundStyle(.secondary)
        }
    }

    private func snippetEditor(snippet: Snippet, group: SnippetGroup) -> some View {
        VStack(alignment: .leading, spacing: FoldclipTheme.Spacing.sm) {
            HStack(alignment: .firstTextBaseline, spacing: FoldclipTheme.Spacing.sm) {
                TextField(
                    "片段标题",
                    text: Binding(
                        get: { model.draftTitle },
                        set: { model.setTitle($0) }
                    )
                )
                .textFieldStyle(.roundedBorder)
                .font(.title3.weight(.semibold))
                .focused($isTitleFocused)
                .onSubmit {
                    perform { try model.saveDraft() }
                }
                .accessibilityIdentifier("snippetTitle")

                Text(SnippetManagerViewModel.displayName(for: group))
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, FoldclipTheme.Spacing.sm)
                    .padding(.vertical, 3)
                    .background(Capsule().fill(Color.primary.opacity(0.06)))

                Spacer(minLength: FoldclipTheme.Spacing.sm)

                Text(snippet.summary.relativePath)
                    .font(.caption)
                    .monospaced()
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .textSelection(.enabled)
                    .help("同步文件夹内的相对路径")
            }

            HStack(spacing: FoldclipTheme.Spacing.md) {
                Toggle(
                    "等宽字体",
                    isOn: Binding(
                        get: { model.usesMonospaceEditor },
                        set: { model.setUsesMonospaceEditor($0) }
                    )
                )
                .controlSize(.small)

                Toggle(
                    "启用",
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
                    Text(model.canSave ? "未保存更改" : "片段标题不能为空")
                        .font(.caption)
                        .foregroundStyle(model.canSave ? .orange : .red)
                } else if model.lastSavedPath == snippet.summary.relativePath {
                    Text("已保存")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }

                Button("保存") {
                    perform { try model.saveDraft() }
                }
                .keyboardShortcut("s", modifiers: .command)
                .disabled(!model.canSave)
            }

            TextEditor(
                text: Binding(
                    get: { model.draftBody },
                    set: { model.setBody($0) }
                )
            )
            .font(model.usesMonospaceEditor ? Font.system(.body, design: .monospaced) : Font.body)
            .scrollContentBackground(.hidden)
            .padding(FoldclipTheme.Spacing.sm)
            .background(
                RoundedRectangle(cornerRadius: FoldclipTheme.Radius.control, style: .continuous)
                    .fill(Color(nsColor: .textBackgroundColor))
            )
            .adaptiveSurfaceOutline(cornerRadius: FoldclipTheme.Radius.control)
            .focused($isEditorFocused)
            .accessibilityIdentifier("snippetBody")

            Text("以纯 Markdown 格式保存；按 ⌘S、失焦或切换选中项时自动保存。")
                .font(.caption)
                .foregroundStyle(.secondary)
        }
        .padding(FoldclipTheme.Spacing.md)
    }

    private var emptyState: some View {
        ContentUnavailableView {
            Label(
                model.groups.isEmpty ? "还没有任何片段" : "未选择分组或片段",
                systemImage: model.groups.isEmpty ? "doc.text" : "sidebar.left"
            )
        } description: {
            Text(
                model.groups.isEmpty
                    ? "点击「新建片段」可直接开始编写（将自动创建「默认片段」分组），也可先创建自定义分组。"
                    : "在左侧栏选择一个分组查看详情，或选择一个片段开始编辑。"
            )
        } actions: {
            HStack(spacing: FoldclipTheme.Spacing.sm) {
                Button {
                    createQuickSnippet()
                } label: {
                    Label("新建片段", systemImage: "doc.badge.plus")
                }
                .buttonStyle(.borderedProminent)

                Button {
                    draft.nameText = ""
                    draft.isCreatingGroup = true
                } label: {
                    Label("新建分组", systemImage: "folder.badge.plus")
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private func statusBadge(_ text: String, tint: Color) -> some View {
        Text(text)
            .font(.caption2.weight(.medium))
            .foregroundStyle(tint)
            .padding(.horizontal, 6)
            .padding(.vertical, 2)
            .background(Capsule().fill(tint.opacity(0.12)))
    }

    // MARK: - Actions

    private func createQuickSnippet(inGroup explicitGroupID: String? = nil) {
        perform {
            let created = try model.createQuickSnippet(inGroup: explicitGroupID)
            draft.expandedGroups.insert(created.summary.groupId)
        }
    }

    private func focusSnippetTitle() {
        isGroupNameFocused = false
        isEditorFocused = false
        // Wait one run-loop turn so SwiftUI inserts the snippet title TextField before focusing.
        DispatchQueue.main.async {
            guard case .snippet = model.selection else { return }
            isTitleFocused = true
        }
    }

    private func perform(_ operation: () throws -> Void) {
        do {
            try operation()
        } catch {
            model.lastError = FoldclipStore.userFacingErrorMessage(for: error)
        }
    }
}

private struct GroupRow: View {
    let name: String
    let isBuiltIn: Bool
    let isEnabled: Bool
    let count: UInt32

    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: isBuiltIn ? "tray" : "folder")
                .foregroundStyle(isEnabled ? Color.secondary : Color.secondary.opacity(0.55))
            Text(name)
                .fontWeight(.medium)
                .foregroundStyle(isEnabled ? .primary : .secondary)
                .lineLimit(1)
            if !isEnabled {
                Image(systemName: "pause.circle")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .help("已禁用")
            }
            Spacer(minLength: 4)
            Text("\(count)")
                .font(.caption)
                .monospacedDigit()
                .foregroundStyle(isEnabled ? .secondary : .tertiary)
                .padding(.horizontal, 6)
                .padding(.vertical, 1)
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
                .foregroundStyle(isEnabled ? .primary : .secondary)
                .lineLimit(1)
            if hasConflict {
                Image(systemName: "exclamationmark.triangle.fill")
                    .foregroundStyle(.orange)
                    .help("存在同步冲突")
            }
            if !isEnabled {
                Image(systemName: "pause.circle")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .help("已禁用")
            }
        }
    }
}
