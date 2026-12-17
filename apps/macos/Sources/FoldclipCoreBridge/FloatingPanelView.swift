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

/// Content of the floating panel: search field + mode capsule, single-line summary rows, thin hint bar.
/// Rows render `ClipSummary` text and the cached thumbnail only; full text and images are
/// loaded by the preview / paste paths in `FloatingPanelController`.
struct FloatingPanelView: View {
    static let coreHints: [(key: String, label: String)] = [
        ("↵", "粘贴"),
        ("⌘P", "置顶"),
        ("Space", "预览"),
        ("Tab", "切换"),
    ]

    private static let coordinateSpaceName = "floatingPanel"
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
        .coordinateSpace(name: Self.coordinateSpaceName)
        .frame(minWidth: 400, minHeight: 440)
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
            controller.setSearchText(text)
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

    /// Snippet-page-only shortcut to **Snippet Management**; same wording and folder motif as
    /// the menu bar item. Registered as an interactive rect so a click never drags the panel.
    private var manageSnippetsButton: some View {
        Button {
            controller.openSnippetManagement()
        } label: {
            Image(systemName: "folder.badge.gearshape")
                .font(.system(size: 12))
                .foregroundStyle(FoldclipTheme.Contrast.iconColor(isSelected: false, for: colorScheme))
                .frame(width: 26, height: 26)
                .background(
                    RoundedRectangle(cornerRadius: Self.controlRadius, style: .continuous)
                        .fill(FoldclipTheme.Surface.controlFillColor(for: colorScheme))
                )
                .adaptiveSurfaceOutline(cornerRadius: Self.controlRadius)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help("管理片段…")
        .accessibilityLabel("管理片段…")
        .background(
            InteractiveRectTracker(coordinateSpace: Self.coordinateSpaceName) { rect in
                controller.setInteractiveHeaderRect(rect, for: "manageSnippetsButton")
            }
        )
    }

    // MARK: - Header

    private var header: some View {
        HStack(spacing: FoldclipTheme.Spacing.compact) {
            HStack(spacing: FoldclipTheme.Spacing.xs) {
                Image(systemName: "magnifyingglass")
                    .font(.system(size: 12))
                    .foregroundStyle(FoldclipTheme.Contrast.iconColor(isSelected: false, for: colorScheme))
                TextField(
                    "",
                    text: $draft.searchText,
                    prompt: Text(state.mode == .history ? "搜索剪贴条目…" : "搜索片段…")
                        .foregroundStyle(FoldclipTheme.Contrast.placeholderColor(for: colorScheme))
                )
                .textFieldStyle(.plain)
                .font(.system(size: 13))
                .focused($searchFocused)
                if !draft.searchText.isEmpty {
                    Button {
                        draft.searchText = ""
                    } label: {
                        Image(systemName: "xmark.circle.fill")
                            .font(.system(size: 12))
                            .foregroundStyle(FoldclipTheme.Contrast.iconColor(isSelected: false, for: colorScheme))
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(.horizontal, FoldclipTheme.Spacing.sm)
            .padding(.vertical, FoldclipTheme.Spacing.xs)
            .frame(maxWidth: .infinity)
            .frame(height: 26)
            .background(
                RoundedRectangle(cornerRadius: Self.controlRadius, style: .continuous)
                    .fill(FoldclipTheme.Surface.controlFillColor(for: colorScheme))
            )
            .adaptiveSurfaceOutline(cornerRadius: Self.controlRadius)
            .background(
                InteractiveRectTracker(coordinateSpace: Self.coordinateSpaceName) { rect in
                    controller.setInteractiveHeaderRect(rect, for: "searchBox")
                }
            )

            modeCapsule
                .fixedSize(horizontal: true, vertical: false)
                .background(
                    InteractiveRectTracker(coordinateSpace: Self.coordinateSpaceName) { rect in
                        controller.setInteractiveHeaderRect(rect, for: "modeCapsule")
                    }
                )
            if state.mode == .snippets {
                manageSnippetsButton
            }
        }
        .padding(.horizontal, Self.edgeInset)
        .padding(.vertical, FoldclipTheme.Spacing.compact)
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
            controller.switchMode(mode)
        } label: {
            Text(title)
                .font(.system(size: 11, weight: isActive ? .semibold : .regular))
                .padding(.horizontal, FoldclipTheme.Spacing.sm)
                .padding(.vertical, 3)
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
                LazyVStack(spacing: PanelRowView.rowSpacing) {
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
            .onChange(of: state.selectionScrollRequestID) { _, _ in
                let rows = state.rows
                let index = state.selectedIndex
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
        let searchSnippetGroupName: String? = if case .searchSnippet(let snippet) = row {
            state.groupName(for: snippet)
        } else {
            nil
        }
        let isHighlighted = state.isMainRowHighlighted(at: index)
        PanelRowView(
            row: row,
            isSelected: isHighlighted,
            query: state.isSearching ? state.trimmedSearch : "",
            state: state,
            store: store,
            groupName: searchSnippetGroupName
        )
        .background {
            if row.isGroupHeader {
                InteractiveRectTracker(coordinateSpace: Self.coordinateSpaceName) { rect in
                    controller.setGroupHeaderRect(rect, for: row.id)
                }
            }
        }
        .onTapGesture {
            controller.click(index: index)
        }
        .onHover { hovering in
            controller.hover(index: index, isHovering: hovering)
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
            .padding(.horizontal, 10)
            .padding(.top, 5)
            .padding(.bottom, FoldclipTheme.Spacing.xxs)
    }

    private var emptyState: some View {
        let emptyColor = FoldclipTheme.Contrast.secondaryTextColor(isSelected: false, for: colorScheme)
        return VStack(spacing: FoldclipTheme.Spacing.compact) {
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
        HStack(spacing: FoldclipTheme.Spacing.compact) {
            Image(systemName: "square.and.pencil")
                .font(.system(size: 12))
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
            .frame(width: 112)
            Button("保存") { controller.submitSnippetSave() }
                .buttonStyle(.borderedProminent)
                .controlSize(.small)
            Button("取消") { state.cancelSnippetSave() }
                .buttonStyle(.bordered)
                .controlSize(.small)
        }
        .padding(.horizontal, FoldclipTheme.Spacing.sm)
        .padding(.vertical, FoldclipTheme.Spacing.compact)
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

    /// Every core hint stays on a single ~24pt bar at the 420pt panel width.
    private var hintBar: some View {
        HStack(spacing: 10) {
            ForEach(Self.coreHints, id: \.key) { item in
                hint(item.key, item.label)
            }
        }
        .padding(.horizontal, 10)
        .frame(maxWidth: .infinity)
        .frame(height: 24)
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
                .padding(.horizontal, FoldclipTheme.Spacing.xs)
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

struct PanelRowView: View {
    static let rowHeight: CGFloat = 28
    static let rowSpacing: CGFloat = 1

    private static let rowHorizontalInset: CGFloat = FoldclipTheme.Spacing.compact
    private static let rowContentHorizontalPadding: CGFloat = 10
    private static let rowCornerRadius = FoldclipTheme.Radius.inner(
        outer: FoldclipTheme.Radius.panel,
        padding: rowHorizontalInset
    )

    let row: PanelRow
    let isSelected: Bool
    let query: String
    let shortcut: PanelRowShortcut?
    let groupName: String?
    let snippetBodyPreview: String?
    let thumbnail: NSImage?
    let fileIcon: NSImage?
    @Environment(\.colorScheme) private var colorScheme

    @MainActor
    init(
        row: PanelRow,
        isSelected: Bool,
        query: String,
        state: PanelNavigationState,
        store: FoldclipStore,
        groupName: String? = nil
    ) {
        self.row = row
        self.isSelected = isSelected
        self.query = query
        self.shortcut = state.shortcut(for: row)
        self.groupName = groupName
        self.snippetBodyPreview = row.snippet.flatMap {
            PanelRowPresentation.snippetBodyPreview(
                body: store.snippetBody(forRelativePath: $0.relativePath),
                title: $0.title
            )
        }
        self.thumbnail = row.clip.flatMap(store.thumbnail(for:))
        self.fileIcon = row.clip.flatMap { $0.kind == .file ? store.fileIcon(for: $0) : nil }
    }

    var body: some View {
        HStack(spacing: 7) {
            icon
            title
            Spacer(minLength: FoldclipTheme.Spacing.compact)
            if let trailingTag {
                Text(trailingTag)
                    .font(.system(size: 11))
                    .foregroundStyle(FoldclipTheme.Contrast.secondaryTextColor(isSelected: isSelected, for: colorScheme))
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .frame(maxWidth: 84, alignment: .trailing)
            }
            if row.isGroupHeader {
                Image(systemName: "chevron.right")
                    .font(.system(size: 10, weight: .semibold))
                    .foregroundStyle(FoldclipTheme.Contrast.iconColor(isSelected: isSelected, for: colorScheme))
                    .frame(minWidth: 16, alignment: .trailing)
            } else if row.isPinnedClip {
                Image(systemName: "pin.fill")
                    .font(.system(size: 10))
                    .foregroundStyle(FoldclipTheme.Contrast.iconColor(isSelected: isSelected, for: colorScheme))
                    .frame(minWidth: 16, alignment: .trailing)
            } else if let shortcut {
                Text(shortcut.label)
                    .font(.system(size: 11, weight: .medium, design: .monospaced))
                    .foregroundStyle(FoldclipTheme.Contrast.slotBadgeTextColor(isSelected: isSelected, for: colorScheme))
                    .frame(minWidth: shortcut.isPlainDigit ? 14 : 24, alignment: .trailing)
            }
        }
        .padding(.horizontal, Self.rowContentHorizontalPadding)
        .padding(.vertical, 3)
        .frame(minHeight: Self.rowHeight)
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
            case .foldGroup:
                Image(systemName: "clock.arrow.circlepath")
                    .font(.system(size: 12))
                    .foregroundStyle(iconColor)
            case .snippetGroup:
                Image(systemName: "folder")
                    .font(.system(size: 12))
                    .foregroundStyle(iconColor)
            case .pinned(let clip), .recent(let clip, _), .foldedClip(let clip, _), .searchClip(let clip):
                switch clip.kind {
                case .image:
                    if let thumbnail {
                        Image(nsImage: thumbnail)
                            .resizable()
                            .scaledToFill()
                            .frame(width: 24, height: 18)
                            .adaptiveImageOutline(cornerRadius: FoldclipTheme.Radius.thumbnail)
                    } else {
                        Image(systemName: "photo")
                            .font(.system(size: 12))
                            .foregroundStyle(iconColor)
                            .frame(width: 24, height: 18)
                    }
                case .file:
                    if let fileIcon {
                        Image(nsImage: fileIcon)
                            .resizable()
                            .interpolation(.high)
                            .frame(width: 16, height: 16)
                    } else {
                        Image(systemName: "doc")
                            .font(.system(size: 12))
                            .foregroundStyle(iconColor)
                    }
                case .text:
                    Image(systemName: "doc.text")
                        .font(.system(size: 12))
                        .foregroundStyle(iconColor)
                }
            case .snippet, .searchSnippet:
                Image(systemName: "text.alignleft")
                    .font(.system(size: 12))
                    .foregroundStyle(iconColor)
            }
        }
        .frame(width: 24)
    }

    @ViewBuilder
    private var title: some View {
        switch row {
        case .foldGroup(let group):
            HStack(spacing: FoldclipTheme.Spacing.compact) {
                Text(PanelRowPresentation.foldGroupLabel(for: group))
                    .font(.system(size: 12.5, weight: .medium))
                    .monospacedDigit()
                    .foregroundStyle(FoldclipTheme.Contrast.primaryTextColor(isSelected: isSelected))
                Text("\(group.count) 条")
                    .font(.system(size: 11))
                    .monospacedDigit()
                    .foregroundStyle(FoldclipTheme.Contrast.secondaryTextColor(isSelected: isSelected, for: colorScheme))
            }
        case .snippetGroup(let group):
            HStack(spacing: FoldclipTheme.Spacing.compact) {
                Text(group.displayName)
                    .font(.system(size: 12.5, weight: .medium))
                    .foregroundStyle(FoldclipTheme.Contrast.primaryTextColor(isSelected: isSelected))
                    .lineLimit(1)
                    .truncationMode(.tail)
                Text("\(group.snippetCount)")
                    .font(.system(size: 11))
                    .monospacedDigit()
                    .foregroundStyle(FoldclipTheme.Contrast.secondaryTextColor(isSelected: isSelected, for: colorScheme))
            }
        case .pinned(let clip), .recent(let clip, _), .foldedClip(let clip, _), .searchClip(let clip):
            if let pathHint = PanelRowPresentation.clipSecondaryPathHint(for: clip) {
                HStack(spacing: FoldclipTheme.Spacing.compact) {
                    rowTitleText(PanelRowPresentation.clipPrimaryText(for: clip))
                        .layoutPriority(1)
                    Text(pathHint)
                        .font(.system(size: 11.5))
                        .foregroundStyle(FoldclipTheme.Contrast.secondaryTextColor(isSelected: isSelected, for: colorScheme))
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .layoutPriority(0)
                }
            } else {
                rowTitleText(PanelRowPresentation.clipPrimaryText(for: clip))
            }
        case .snippet(let snippet), .searchSnippet(let snippet):
            HStack(spacing: FoldclipTheme.Spacing.compact) {
                rowTitleText(snippet.title)
                    .layoutPriority(1)
                if let snippetBodyPreview {
                    Text(snippetBodyPreview)
                        .font(.system(size: 12))
                        .foregroundStyle(FoldclipTheme.Contrast.secondaryTextColor(isSelected: isSelected, for: colorScheme))
                        .lineLimit(1)
                        .truncationMode(.tail)
                        .layoutPriority(0)
                }
            }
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

    private var trailingTag: String? {
        PanelRowPresentation.trailingTag(for: row, groupName: groupName)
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

/// Reports the tracked view's frame in `coordinateSpace`; `nil` once it leaves the hierarchy.
private struct InteractiveRectTracker: View {
    let coordinateSpace: String
    let onChange: (CGRect?) -> Void

    var body: some View {
        GeometryReader { proxy in
            let frame = proxy.frame(in: .named(coordinateSpace))
            Color.clear
                .onAppear { onChange(frame) }
                .onChange(of: frame) { _, newFrame in onChange(newFrame) }
                .onDisappear { onChange(nil) }
        }
    }
}
