import AppKit
import SwiftUI

/// Text field contents of the panel view. Owned by `FloatingPanelController` so the draft
/// survives view re-creation and can be reset by the controller.
@MainActor
@Observable
public final class PanelViewDraft {
    public var searchText = ""
    public var saveTitle = ""
    public var saveGroupID = ""

    public init() {}
}

/// Content of the floating panel: mode capsule, search field, summary rows, hint bar.
/// Rows render `ClipSummary` text and the cached thumbnail only; full text and images are
/// loaded by the preview / paste paths in `FloatingPanelController`.
struct FloatingPanelView: View {
    private static let edgeInset: CGFloat = 6
    private static let controlRadius = FoldclipTheme.Radius.inner(
        outer: FoldclipTheme.Radius.panel,
        padding: edgeInset
    )
    private static let capsuleInnerPadding: CGFloat = 2
    private static let capsuleInnerRadius = FoldclipTheme.Radius.inner(
        outer: controlRadius,
        padding: capsuleInnerPadding
    )

    let controller: FloatingPanelController

    private var state: PanelNavigationState { controller.state }
    private var store: FoldclipStore { controller.dependencies.store }
    private var preferences: LocalPreferencesStore { controller.dependencies.preferences }

    @Bindable private var draft: PanelViewDraft
    @Environment(\.colorScheme) private var colorScheme
    @FocusState private var searchFocused: Bool
    @FocusState private var saveTitleFocused: Bool

    init(controller: FloatingPanelController) {
        self.controller = controller
        self.draft = controller.draft
    }

    var body: some View {
        VStack(spacing: 0) {
            header
            Divider()
            list
            Divider()
            footer
        }
        .frame(minWidth: 520, minHeight: 400)
        .floatingPanelSurface()
        .onAppear {
            focusSearchField()
        }
        .onChange(of: searchFocused) { _, focused in
            controller.setSearchFocused(focused)
        }
        .onChange(of: state.pendingSnippetSave) { _, clip in
            if clip == nil {
                focusSearchField()
            } else {
                focusSaveForm()
            }
        }
        .onChange(of: draft.searchText) { _, text in
            state.setSearchText(text)
        }
        .onChange(of: state.searchText) { _, text in
            if text != draft.searchText { draft.searchText = text }
        }
        .onChange(of: state.focusRequestID) { _, _ in
            focusSearchField()
        }
    }

    /// Keyboard focus follows the footer: the save form owns it while open, the search field
    /// the rest of the time. `controller.setSearchFocused` keeps key routing in step.
    private func focusSaveForm() {
        searchFocused = false
        guard state.pendingSnippetSave != nil else { return }
        // The Title field is inserted by the same SwiftUI update that opens the form; assigning
        // `@FocusState` before that update commits is dropped, so focus it on the next turn of
        // the run loop once the TextField exists.
        DispatchQueue.main.async {
            guard state.pendingSnippetSave != nil else { return }
            saveTitleFocused = true
        }
    }

    private func focusSearchField() {
        saveTitleFocused = false
        searchFocused = true
        controller.setSearchFocused(true)
    }

    // MARK: - Header

    private var header: some View {
        HStack(spacing: FoldclipTheme.Spacing.sm) {
            modeCapsule
            HStack(spacing: 6) {
                Image(systemName: "magnifyingglass")
                    .foregroundStyle(FoldclipTheme.Contrast.iconColor(isSelected: false, for: colorScheme))
                TextField(
                    "",
                    text: $draft.searchText,
                    prompt: Text(state.mode == .history ? "搜索剪贴条目…" : "搜索片段…")
                        .foregroundStyle(FoldclipTheme.Contrast.placeholderColor(for: colorScheme))
                )
                .textFieldStyle(.plain)
                .font(.system(size: 14))
                .focused($searchFocused)
                if !draft.searchText.isEmpty {
                    Button {
                        draft.searchText = ""
                    } label: {
                        Image(systemName: "xmark.circle.fill")
                            .foregroundStyle(FoldclipTheme.Contrast.iconColor(isSelected: false, for: colorScheme))
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(.horizontal, FoldclipTheme.Spacing.sm)
            .padding(.vertical, 6)
            .background(
                RoundedRectangle(cornerRadius: Self.controlRadius, style: .continuous)
                    .fill(FoldclipTheme.Surface.controlFillColor(for: colorScheme))
            )
            .adaptiveSurfaceOutline(cornerRadius: Self.controlRadius)
        }
        .padding(.horizontal, Self.edgeInset)
        .padding(.top, Self.edgeInset)
        .padding(.bottom, FoldclipTheme.Spacing.sm)
    }

    private var modeCapsule: some View {
        HStack(spacing: Self.capsuleInnerPadding) {
            capsuleButton("历史", mode: .history)
            capsuleButton("片段", mode: .snippets)
        }
        .padding(Self.capsuleInnerPadding)
        .background(
            RoundedRectangle(cornerRadius: Self.controlRadius, style: .continuous)
                .fill(FoldclipTheme.Surface.controlFillColor(for: colorScheme))
        )
        .adaptiveSurfaceOutline(cornerRadius: Self.controlRadius)
    }

    private func capsuleButton(_ title: String, mode: PanelMode) -> some View {
        let isActive = state.mode == mode
        let innerShape = RoundedRectangle(cornerRadius: Self.capsuleInnerRadius, style: .continuous)
        return Button {
            state.switchMode(mode)
        } label: {
            Text(title)
                .font(.system(size: 12, weight: isActive ? .semibold : .regular))
                .padding(.horizontal, 10)
                .padding(.vertical, 5)
                .background(innerShape.fill(isActive ? FoldclipTheme.Contrast.selectedSurfaceFillColor : Color.clear))
                .foregroundStyle(
                    isActive
                        ? Color.white
                        : FoldclipTheme.Contrast.secondaryTextColor(isSelected: false, for: colorScheme)
                )
                .contentShape(innerShape)
        }
        .buttonStyle(.plain)
    }

    // MARK: - List

    private var list: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(spacing: 2) {
                    let rows = state.rows
                    ForEach(Array(rows.enumerated()), id: \.element.id) { index, row in
                        rowView(row, index: index)
                    }
                    if rows.isEmpty {
                        emptyState
                    }
                }
                .padding(.vertical, FoldclipTheme.Spacing.xs)
            }
            .onChange(of: state.selectedIndex) { _, index in
                let rows = state.rows
                guard rows.indices.contains(index) else { return }
                proxy.scrollTo(rows[index].id, anchor: .center)
            }
        }
    }

    @ViewBuilder
    private func rowView(_ row: PanelRow, index: Int) -> some View {
        if let label = sectionLabel(index) {
            sectionHeader(label)
        }
        PanelRowView(
            row: row,
            isSelected: index == state.selectedIndex,
            isExpanded: isExpanded(row),
            query: state.isSearching ? state.trimmedSearch : "",
            groupName: row.snippet.map(state.groupName(for:)),
            thumbnail: row.clip.flatMap(store.thumbnail(for:))
        )
        .onTapGesture {
            controller.click(index: index)
        }
        .onHover { hovering in
            controller.hover(index: index, isHovering: hovering)
        }
    }

    private func isExpanded(_ row: PanelRow) -> Bool {
        switch row {
        case .foldGroup(let group): state.expandedFoldGroupIndex == group.index
        case .snippetGroup(let group): state.expandedSnippetGroupId == group.id
        default: false
        }
    }

    /// "置顶条目" / "最近历史" / "更早历史" above the first row of each section (history, no search).
    private func sectionLabel(_ index: Int) -> String? {
        guard !state.isSearching, state.mode == .history, state.rows.indices.contains(index) else { return nil }
        let rows = state.rows
        let previous: PanelRow? = index > 0 ? rows[index - 1] : nil
        switch rows[index] {
        case .pinned:
            if case .pinned = previous { return nil }
            return "置顶条目"
        case .recent:
            if case .pinned = previous { return "最近历史" }
            return index == 0 ? "最近历史" : nil
        case .foldGroup:
            if case .foldGroup = previous { return nil }
            return "更早历史"
        default:
            return nil
        }
    }

    private func sectionHeader(_ title: String) -> some View {
        Text(title)
            .font(.caption2.weight(.semibold))
            .foregroundStyle(FoldclipTheme.Contrast.sectionHeaderColor(for: colorScheme))
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, FoldclipTheme.Spacing.md)
            .padding(.top, FoldclipTheme.Spacing.sm)
            .padding(.bottom, 2)
    }

    private var emptyState: some View {
        let emptyColor = FoldclipTheme.Contrast.secondaryTextColor(isSelected: false, for: colorScheme)
        return VStack(spacing: 6) {
            Image(systemName: "tray")
                .font(.title2)
                .foregroundStyle(emptyColor)
            Text(state.isSearching ? "没有匹配结果" : (state.mode == .history ? "暂无历史条目" : "暂无片段"))
                .font(.callout)
                .foregroundStyle(emptyColor)
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 48)
    }

    // MARK: - Footer

    @ViewBuilder
    private var footer: some View {
        if state.pendingSnippetSave != nil {
            saveForm
        } else if preferences.preferences.showShortcutHints {
            hintBar
        }
    }

    private var saveForm: some View {
        HStack(spacing: 8) {
            Image(systemName: "square.and.pencil")
                .foregroundStyle(FoldclipTheme.Contrast.iconColor(isSelected: false, for: colorScheme))
            TextField("片段标题", text: $draft.saveTitle)
                .textFieldStyle(.roundedBorder)
                .font(.system(size: 12))
                .focused($saveTitleFocused)
                .onSubmit { controller.submitSnippetSave() }
            Picker("片段分组", selection: $draft.saveGroupID) {
                ForEach(state.snippetGroups, id: \.id) { group in
                    Text(group.displayName).tag(group.id)
                }
            }
            .labelsHidden()
            .frame(width: 140)
            Button("保存") { controller.submitSnippetSave() }
                .buttonStyle(.borderedProminent)
                .controlSize(.small)
            Button("取消") { state.cancelSnippetSave() }
                .buttonStyle(.bordered)
                .controlSize(.small)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .onAppear {
            draft.saveTitle = state.snippetSaveTitle
            draft.saveGroupID = state.snippetSaveGroupID ?? ""
            focusSaveForm()
        }
        .onChange(of: draft.saveTitle) { _, title in
            state.snippetSaveTitle = title
        }
        .onChange(of: draft.saveGroupID) { _, id in
            state.snippetSaveGroupID = id.isEmpty ? nil : id
        }
    }

    /// Every hint stays on one line at the minimum panel width: the texts take their ideal
    /// width instead of wrapping ("Snippet" must never break into "Snipp e t").
    private var hintBar: some View {
        HStack(spacing: 6) {
            hint("↵", "粘贴")
            hint("⌥↵", "复制")
            hint("⌘P", "置顶")
            hint("⌘S", "存片段")
            hint("⌥⌫", "删除")
            hint("Space", "预览")
            hint("Tab", "切换")
            hint("Esc", "关闭")
        }
        .padding(.horizontal, 8)
        .frame(maxWidth: .infinity)
        .padding(.vertical, 6)
        .background(FoldclipTheme.Surface.footerFillColor(for: colorScheme))
    }

    private func hint(_ key: String, _ label: String) -> some View {
        HStack(spacing: 3) {
            Text(key)
                .font(.system(size: 10, weight: .semibold))
                .monospacedDigit()
                .foregroundStyle(FoldclipTheme.Contrast.hintKeyColor(for: colorScheme))
                .lineLimit(1)
                .fixedSize(horizontal: true, vertical: false)
                .padding(.horizontal, 4)
                .padding(.vertical, 1)
                .background(
                    RoundedRectangle(cornerRadius: FoldclipTheme.Radius.keycap, style: .continuous)
                        .fill(FoldclipTheme.Contrast.hintKeyFillColor(for: colorScheme))
                )
                .adaptiveSurfaceOutline(cornerRadius: FoldclipTheme.Radius.keycap)
            Text(label)
                .font(.caption2)
                .foregroundStyle(FoldclipTheme.Contrast.hintLabelColor(for: colorScheme))
                .lineLimit(1)
                .fixedSize(horizontal: true, vertical: false)
        }
    }
}

// MARK: - Row

private struct PanelRowView: View {
    private static let rowHorizontalInset: CGFloat = 6
    private static let rowCornerRadius = FoldclipTheme.Radius.inner(
        outer: FoldclipTheme.Radius.panel,
        padding: rowHorizontalInset
    )
    // Compact 30x22 thumbnail uses a 4pt continuous corner radius for balanced proportions.
    private static let thumbnailCornerRadius: CGFloat = 4

    let row: PanelRow
    let isSelected: Bool
    let isExpanded: Bool
    let query: String
    let groupName: String?
    let thumbnail: NSImage?
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        HStack(spacing: FoldclipTheme.Spacing.sm) {
            if let slot = row.slot {
                Text(PanelRow.slotLabel(slot))
                    .font(.system(size: 11, weight: .semibold))
                    .monospacedDigit()
                    .foregroundStyle(FoldclipTheme.Contrast.slotBadgeTextColor(isSelected: isSelected, for: colorScheme))
                    .frame(width: 18, height: 18)
                    .background(
                        Circle().fill(
                            FoldclipTheme.Contrast.slotBadgeFillColor(isSelected: isSelected, for: colorScheme)
                        )
                    )
            }
            icon
            VStack(alignment: .leading, spacing: 2) {
                title
                if let secondary {
                    Text(secondary)
                        .font(.system(size: 11))
                        .foregroundStyle(FoldclipTheme.Contrast.secondaryTextColor(isSelected: isSelected, for: colorScheme))
                        .lineLimit(1)
                        .truncationMode(.tail)
                }
            }
            Spacer(minLength: FoldclipTheme.Spacing.sm)
            if let trailing {
                Text(trailing)
                    .font(.system(size: 11))
                    .foregroundStyle(FoldclipTheme.Contrast.secondaryTextColor(isSelected: isSelected, for: colorScheme))
                    .lineLimit(1)
                    .truncationMode(.tail)
            }
        }
        .padding(.horizontal, FoldclipTheme.Spacing.md)
        .padding(.vertical, 7)
        .background(
            RoundedRectangle(cornerRadius: Self.rowCornerRadius, style: .continuous)
                .fill(isSelected ? FoldclipTheme.Contrast.selectedSurfaceFillColor : Color.clear)
                .padding(.horizontal, Self.rowHorizontalInset)
        )
        .contentShape(Rectangle())
    }

    private var icon: some View {
        let iconColor = FoldclipTheme.Contrast.iconColor(isSelected: isSelected, for: colorScheme)
        return Group {
            switch row {
            case .foldGroup, .snippetGroup:
                chevron
            case .pinned(let clip), .recent(let clip, _), .foldedClip(let clip, _), .searchClip(let clip):
                if clip.kind == .image {
                    if let thumbnail {
                        Image(nsImage: thumbnail)
                            .resizable()
                            .scaledToFill()
                            .frame(width: 30, height: 22)
                            .adaptiveImageOutline(cornerRadius: Self.thumbnailCornerRadius)
                    } else {
                        Image(systemName: "photo")
                            .foregroundStyle(iconColor)
                            .frame(width: 30, height: 22)
                    }
                } else {
                    Image(systemName: "doc.text")
                        .foregroundStyle(iconColor)
                }
            case .snippet, .searchSnippet:
                Image(systemName: "text.alignleft")
                    .foregroundStyle(iconColor)
            }
        }
        .frame(width: 30)
    }

    private var chevron: some View {
        Image(systemName: "chevron.right")
            .font(.system(size: 10, weight: .semibold))
            .foregroundStyle(FoldclipTheme.Contrast.iconColor(isSelected: isSelected, for: colorScheme))
            .rotationEffect(.degrees(isExpanded ? 90 : 0))
    }

    @ViewBuilder
    private var title: some View {
        switch row {
        case .foldGroup(let group):
            HStack(spacing: 6) {
                Text(foldLabel(group))
                    .font(.system(size: 13, weight: .medium))
                    .monospacedDigit()
                    .foregroundStyle(FoldclipTheme.Contrast.primaryTextColor(isSelected: isSelected))
                Text("\(group.count) 条")
                    .font(.caption)
                    .monospacedDigit()
                    .foregroundStyle(FoldclipTheme.Contrast.secondaryTextColor(isSelected: isSelected, for: colorScheme))
            }
        case .snippetGroup(let group):
            HStack(spacing: 6) {
                Text(group.displayName)
                    .font(.system(size: 13, weight: .medium))
                    .foregroundStyle(FoldclipTheme.Contrast.primaryTextColor(isSelected: isSelected))
                    .lineLimit(1)
                    .truncationMode(.tail)
                Text("\(group.snippetCount)")
                    .font(.caption)
                    .monospacedDigit()
                    .foregroundStyle(FoldclipTheme.Contrast.secondaryTextColor(isSelected: isSelected, for: colorScheme))
            }
        case .pinned(let clip), .recent(let clip, _), .foldedClip(let clip, _), .searchClip(let clip):
            rowTitleText(clip.previewText)
        case .snippet(let snippet), .searchSnippet(let snippet):
            rowTitleText(snippet.title)
        }
    }

    private func rowTitleText(_ text: String) -> some View {
        Group {
            if query.isEmpty {
                Text(text)
            } else {
                highlighted(text)
            }
        }
        .font(.system(size: 13))
        .foregroundStyle(FoldclipTheme.Contrast.primaryTextColor(isSelected: isSelected))
        .lineLimit(1)
        .truncationMode(.tail)
    }

    private var secondary: String? {
        switch row {
        case .pinned(let clip), .recent(let clip, _), .foldedClip(let clip, _), .searchClip(let clip):
            return clip.sourceAppName
        default:
            return nil
        }
    }

    private var trailing: String? {
        switch row {
        case .pinned:
            return nil
        case .searchSnippet(let snippet), .snippet(let snippet):
            return groupName ?? PanelNavigationState.displayName(forGroupID: snippet.groupId, rawName: snippet.groupName)
        case .foldGroup, .snippetGroup:
            return nil
        default:
            return nil
        }
    }

    private func foldLabel(_ group: FoldGroup) -> String {
        "\(group.startRank + 1)–\(group.endRank + 1)"
    }

    private func highlighted(_ text: String) -> Text {
        let matchColor = FoldclipTheme.Contrast.primaryTextColor(isSelected: isSelected)
        return SearchHighlight.segments(of: text, matching: query).reduce(into: Text("")) { partial, segment in
            if segment.isMatch {
                partial = partial + Text(segment.text).bold().foregroundStyle(matchColor)
            } else {
                partial = partial + Text(segment.text)
            }
        }
    }
}
