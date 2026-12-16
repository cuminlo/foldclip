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
    let controller: FloatingPanelController

    private var state: PanelNavigationState { controller.state }
    private var store: FoldclipStore { controller.dependencies.store }
    private var preferences: LocalPreferencesStore { controller.dependencies.preferences }

    @Bindable private var draft: PanelViewDraft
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
        .background(.ultraThinMaterial)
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
        HStack(spacing: 10) {
            modeCapsule
            HStack(spacing: 6) {
                Image(systemName: "magnifyingglass")
                    .foregroundStyle(.secondary)
                TextField(
                    "",
                    text: $draft.searchText,
                    prompt: Text(state.mode == .history ? "Search clips…" : "Search snippets…")
                        .foregroundStyle(.secondary)
                )
                .textFieldStyle(.plain)
                .font(.system(size: 14))
                .focused($searchFocused)
                if !draft.searchText.isEmpty {
                    Button {
                        draft.searchText = ""
                    } label: {
                        Image(systemName: "xmark.circle.fill")
                            .foregroundStyle(.secondary)
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 6)
            .background(RoundedRectangle(cornerRadius: 8).fill(Color.primary.opacity(0.06)))
        }
        .padding(.horizontal, 12)
        .padding(.top, 10)
        .padding(.bottom, 8)
    }

    private var modeCapsule: some View {
        HStack(spacing: 2) {
            capsuleButton("History", mode: .history)
            capsuleButton("Snippets", mode: .snippets)
        }
        .padding(2)
        .background(Capsule().fill(Color.primary.opacity(0.06)))
    }

    private func capsuleButton(_ title: String, mode: PanelMode) -> some View {
        let isActive = state.mode == mode
        return Button {
            state.switchMode(mode)
        } label: {
            Text(title)
                .font(.system(size: 12, weight: isActive ? .semibold : .regular))
                .padding(.horizontal, 10)
                .padding(.vertical, 5)
                .background(Capsule().fill(isActive ? Color.accentColor.opacity(0.22) : Color.clear))
                .foregroundStyle(isActive ? Color.primary : Color.secondary)
                .contentShape(Capsule())
        }
        .buttonStyle(.plain)
    }

    // MARK: - List

    private var list: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(spacing: 0) {
                    let rows = state.rows
                    ForEach(Array(rows.enumerated()), id: \.element.id) { index, row in
                        rowView(row, index: index)
                    }
                    if rows.isEmpty {
                        emptyState
                    }
                }
                .padding(.vertical, 4)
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
        .onTapGesture(count: 2) {
            controller.click(index: index, paste: true)
        }
        .onTapGesture {
            controller.click(index: index, paste: false)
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

    /// "Pinned" / "Recent" / "Older" above the first row of each section (history, no search).
    private func sectionLabel(_ index: Int) -> String? {
        guard !state.isSearching, state.mode == .history, state.rows.indices.contains(index) else { return nil }
        let rows = state.rows
        let previous: PanelRow? = index > 0 ? rows[index - 1] : nil
        switch rows[index] {
        case .pinned:
            if case .pinned = previous { return nil }
            return "Pinned"
        case .recent:
            if case .pinned = previous { return "Recent" }
            return index == 0 ? "Recent" : nil
        case .foldGroup:
            if case .foldGroup = previous { return nil }
            return "Older"
        default:
            return nil
        }
    }

    private func sectionHeader(_ title: String) -> some View {
        Text(title.uppercased())
            .font(.caption2.weight(.semibold))
            .foregroundStyle(.secondary)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 16)
            .padding(.top, 8)
            .padding(.bottom, 2)
    }

    private var emptyState: some View {
        VStack(spacing: 6) {
            Image(systemName: "tray")
                .font(.title2)
                .foregroundStyle(.secondary)
            Text(state.isSearching ? "No matches" : (state.mode == .history ? "History is empty" : "No Snippets yet"))
                .font(.callout)
                .foregroundStyle(.secondary)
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
                .foregroundStyle(.secondary)
            TextField("Title", text: $draft.saveTitle)
                .textFieldStyle(.roundedBorder)
                .font(.system(size: 12))
                .focused($saveTitleFocused)
                .onSubmit { controller.submitSnippetSave() }
            Picker("Group", selection: $draft.saveGroupID) {
                ForEach(state.snippetGroups, id: \.id) { group in
                    Text(group.name).tag(group.id)
                }
            }
            .labelsHidden()
            .frame(width: 140)
            Button("Save") { controller.submitSnippetSave() }
                .buttonStyle(.borderedProminent)
                .controlSize(.small)
            Button("Cancel") { state.cancelSnippetSave() }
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
            hint("↵", "Paste")
            hint("⌥↵", "Copy")
            hint("⌘P", "Pin")
            hint("⌘S", "Snippet")
            hint("⌥⌫", "Delete")
            hint("Space", "Preview")
            hint("Tab", "Mode")
            hint("Esc", "Close")
        }
        .padding(.horizontal, 8)
        .frame(maxWidth: .infinity)
        .padding(.vertical, 6)
        .background(Color.primary.opacity(0.04))
    }

    private func hint(_ key: String, _ label: String) -> some View {
        HStack(spacing: 3) {
            Text(key)
                .font(.system(size: 10, weight: .semibold))
                .lineLimit(1)
                .fixedSize(horizontal: true, vertical: false)
                .padding(.horizontal, 3)
                .padding(.vertical, 1)
                .background(RoundedRectangle(cornerRadius: 3).fill(Color.primary.opacity(0.1)))
            Text(label)
                .font(.caption2)
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .fixedSize(horizontal: true, vertical: false)
        }
    }
}

// MARK: - Row

private struct PanelRowView: View {
    let row: PanelRow
    let isSelected: Bool
    let isExpanded: Bool
    let query: String
    let groupName: String?
    let thumbnail: NSImage?

    var body: some View {
        HStack(spacing: 8) {
            if let slot = row.slot {
                Text(PanelRow.slotLabel(slot))
                    .font(.system(size: 11, weight: .semibold))
                    .monospacedDigit()
                    .frame(width: 18, height: 18)
                    .background(Circle().fill(isSelected ? Color.accentColor.opacity(0.35) : Color.primary.opacity(0.08)))
            }
            icon
            VStack(alignment: .leading, spacing: 1) {
                title
                if let secondary {
                    Text(secondary)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
            }
            Spacer(minLength: 8)
            if let trailing {
                Text(trailing)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
        .background(
            RoundedRectangle(cornerRadius: 6)
                .fill(isSelected ? Color.accentColor.opacity(0.2) : Color.clear)
                .padding(.horizontal, 4)
        )
        .contentShape(Rectangle())
    }

    private var icon: some View {
        Group {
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
                            .clipShape(RoundedRectangle(cornerRadius: 4))
                    } else {
                        Image(systemName: "photo")
                            .foregroundStyle(.secondary)
                            .frame(width: 30, height: 22)
                    }
                } else {
                    Image(systemName: "doc.text")
                        .foregroundStyle(.secondary)
                }
            case .snippet, .searchSnippet:
                Image(systemName: "text.alignleft")
                    .foregroundStyle(.secondary)
            }
        }
        .frame(width: 30)
    }

    private var chevron: some View {
        Image(systemName: "chevron.right")
            .font(.system(size: 10, weight: .semibold))
            .foregroundStyle(.secondary)
            .rotationEffect(.degrees(isExpanded ? 90 : 0))
    }

    @ViewBuilder
    private var title: some View {
        switch row {
        case .foldGroup(let group):
            HStack(spacing: 6) {
                Text(foldLabel(group))
                    .font(.system(size: 13, weight: .medium))
                Text("\(group.count) clips")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        case .snippetGroup(let group):
            HStack(spacing: 6) {
                Text(group.name)
                    .font(.system(size: 13, weight: .medium))
                Text("\(group.snippetCount)")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        case .pinned(let clip), .recent(let clip, _), .foldedClip(let clip, _), .searchClip(let clip):
            if query.isEmpty {
                Text(clip.previewText)
                    .font(.system(size: 13))
            } else {
                highlighted(clip.previewText)
                    .font(.system(size: 13))
            }
        case .snippet(let snippet), .searchSnippet(let snippet):
            if query.isEmpty {
                Text(snippet.title)
                    .font(.system(size: 13))
            } else {
                highlighted(snippet.title)
                    .font(.system(size: 13))
            }
        }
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
            return groupName ?? snippet.groupName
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
        SearchHighlight.segments(of: text, matching: query).reduce(into: Text("")) { partial, segment in
            if segment.isMatch {
                partial = partial + Text(segment.text).bold().foregroundStyle(.primary)
            } else {
                partial = partial + Text(segment.text)
            }
        }
    }
}
