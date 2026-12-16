import Foundation
import Observation

public enum PanelMode: String, CaseIterable, Hashable, Sendable {
    case history
    case snippets
}

/// One line of the panel list. Only summaries travel through rows; full text and images are
/// loaded by the preview / paste code paths alone.
public enum PanelRow: Hashable, Identifiable {
    case pinned(ClipSummary)
    /// Recent History Clip; `slot` is 1-based and renders as `1…9, 0`.
    case recent(ClipSummary, slot: Int)
    /// Header of a Fold Group (collapsed or expanded).
    case foldGroup(FoldGroup)
    /// Clip inside the expanded Fold Group; `slot` is 1-based within the group.
    case foldedClip(ClipSummary, slot: Int)
    case searchClip(ClipSummary)
    case searchSnippet(SnippetSummary)
    /// Header of a Snippet Group (collapsed or expanded).
    case snippetGroup(SnippetGroup)
    case snippet(SnippetSummary)

    public var id: String {
        if let clip { return "clip:\(clip.relativePath)" }
        if let snippet { return "snippet:\(snippet.relativePath)" }
        switch self {
        case .foldGroup(let group): return "fold:\(group.index)"
        case .snippetGroup(let group): return "snippetGroup:\(group.id)"
        default: return ""
        }
    }

    public var clip: ClipSummary? {
        switch self {
        case .pinned(let clip), .recent(let clip, _), .foldedClip(let clip, _), .searchClip(let clip):
            return clip
        default:
            return nil
        }
    }

    public var snippet: SnippetSummary? {
        switch self {
        case .searchSnippet(let snippet), .snippet(let snippet): return snippet
        default: return nil
        }
    }

    public var isGroupChild: Bool {
        switch self {
        case .foldedClip, .snippet: return true
        default: return false
        }
    }

    public var isPinnedClip: Bool {
        clip?.zone == .pinned
    }

    public var isGroupHeader: Bool {
        switch self {
        case .foldGroup, .snippetGroup: return true
        default: return false
        }
    }

    public var slot: Int? {
        switch self {
        case .recent(_, let slot), .foldedClip(_, let slot): return slot
        default: return nil
        }
    }

    /// Rows that open in the preview popover.
    public var isPreviewable: Bool {
        clip != nil || snippet != nil
    }

    /// `1…9` for slots 1–9, `0` for slot 10.
    public static func slotLabel(_ slot: Int) -> String {
        slot == 10 ? "0" : String(slot)
    }

    /// Compact trailing keycap/monospace shortcut (`⌘1`–`⌘0`, or `1`–`0` when plain digits are enabled).
    public static func shortcutLabel(for slot: Int, plainNumberKeysEnabled: Bool) -> String? {
        guard (1...10).contains(slot) else { return nil }
        let key = slotLabel(slot)
        return plainNumberKeysEnabled ? key : "⌘\(key)"
    }
}

/// Formatted trailing shortcut metadata for a panel row.
public struct PanelRowShortcut: Equatable, Hashable, Sendable {
    public let label: String
    public let isPlainDigit: Bool

    public init(label: String, isPlainDigit: Bool) {
        self.label = label
        self.isPlainDigit = isPlainDigit
    }
}

/// What the user acted on.
public enum PanelSelection: Hashable {
    case clip(relativePath: String)
    case snippet(relativePath: String)
}

/// Side effects requested by the state machine; the controller performs them.
public enum PanelEffect: Hashable {
    /// Enter (`clipboardOnly == false`) or Option+Enter.
    case paste(PanelSelection, clipboardOnly: Bool)
    /// Cmd+P on a clip: pin or unpin depending on its zone.
    case togglePin(relativePath: String)
    /// Option+Delete / Cmd+Delete.
    case delete(PanelSelection)
    /// Space: open the side preview.
    case preview(PanelSelection)
    /// Esc with nothing left to undo.
    case closePanel
}

/// Keyboard commands after translation from `NSEvent`.
public enum PanelKey: Hashable {
    case up, down, left, right
    case enter, optionEnter
    case escape, tab, space
    /// Plain digit key (requires `plainNumberKeySelectionEnabled`); `0` means slot 10.
    case digit(Int)
    case commandDigit(Int)
    case commandP, commandS
    case commandDelete, optionDelete
}

/// Keyboard state machine of the floating panel: mode, search, selection, single expanded
/// Fold Group / Snippet Group, Esc fallback levels and command routing. Pure logic — core
/// access happens through the injected `DataSource` (search and Fold Group loads only).
@MainActor
@Observable
public final class PanelNavigationState {
    /// Synchronous core reads. Search runs on every keystroke; Fold Group clips are read
    /// when a group expands.
    public struct DataSource {
        public var searchClips: (String) throws -> SearchResults
        public var searchSnippets: (String) throws -> SearchResults
        public var foldGroupClips: (UInt32) throws -> [ClipSummary]

        public init(
            searchClips: @escaping (String) throws -> SearchResults,
            searchSnippets: @escaping (String) throws -> SearchResults,
            foldGroupClips: @escaping (UInt32) throws -> [ClipSummary]
        ) {
            self.searchClips = searchClips
            self.searchSnippets = searchSnippets
            self.foldGroupClips = foldGroupClips
        }

        public static let unavailable = DataSource(
            searchClips: { _ in PanelNavigationState.emptyResults },
            searchSnippets: { _ in PanelNavigationState.emptyResults },
            foldGroupClips: { _ in [] }
        )
    }

    nonisolated static let emptyResults = SearchResults(clips: [], snippets: [])

    public let dataSource: DataSource

    public private(set) var mode: PanelMode = .history
    public private(set) var overview: HistoryOverview?
    public private(set) var snippetGroups: [SnippetGroup] = []
    public private(set) var snippetSummaries: [SnippetSummary] = []
    /// Clips of the expanded Fold Group; empty while collapsed.
    public private(set) var expandedFoldClips: [ClipSummary] = []
    public private(set) var searchResults: SearchResults?
    public var plainNumberKeySelectionEnabled = false
    /// Raw search field text.
    public private(set) var searchText = ""
    public private(set) var selectedIndex = 0
    public private(set) var expandedFoldGroupIndex: UInt32?
    public private(set) var expandedSnippetGroupId: String?
    public private(set) var rows: [PanelRow] = []
    /// Text clip waiting in the "Save as Snippet" form.
    public private(set) var pendingSnippetSave: ClipSummary?
    public var snippetSaveTitle = ""
    public var snippetSaveGroupID: String?
    /// Incremented to ask the view to focus the search field.
    public var focusRequestID = 0
    /// Option is held: hovering a row opens its preview.
    public var isOptionKeyDown = false
    public private(set) var lastError: String?

    public init(dataSource: DataSource = .unavailable) {
        self.dataSource = dataSource
    }

    // MARK: - Derived

    public var trimmedSearch: String {
        searchText.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    public var isSearching: Bool {
        !trimmedSearch.isEmpty
    }

    public var selectedRow: PanelRow? {
        rows.indices.contains(selectedIndex) ? rows[selectedIndex] : nil
    }

    public var selectedSelection: PanelSelection? {
        selection(for: selectedRow)
    }

    public func selection(for row: PanelRow?) -> PanelSelection? {
        if let clip = row?.clip { return .clip(relativePath: clip.relativePath) }
        if let snippet = row?.snippet { return .snippet(relativePath: snippet.relativePath) }
        return nil
    }

    /// Name of the Snippet Group owning `snippet`.
    public func groupName(for snippet: SnippetSummary) -> String {
        let rawName = snippetGroups.first { $0.id == snippet.groupId }?.name ?? snippet.groupName
        return Self.displayName(forGroupID: snippet.groupId, rawName: rawName)
    }

    /// Clips in the currently expanded Fold Group, or the recent list when none is expanded.
    /// These are the rows reachable by digit keys.
    public var digitTargetClips: [ClipSummary] {
        if expandedFoldGroupIndex != nil { return expandedFoldClips }
        return overview?.visibleHistory ?? []
    }

    /// Shortcut metadata shown on the trailing edge of `row` when it is an active digit target.
    public func shortcut(for row: PanelRow) -> PanelRowShortcut? {
        guard !isSearching, mode == .history, let slot = row.slot else { return nil }
        switch row {
        case .recent:
            guard expandedFoldGroupIndex == nil else { return nil }
        case .foldedClip:
            guard expandedFoldGroupIndex != nil else { return nil }
        default:
            return nil
        }
        guard let label = PanelRow.shortcutLabel(for: slot, plainNumberKeysEnabled: plainNumberKeySelectionEnabled) else {
            return nil
        }
        return PanelRowShortcut(label: label, isPlainDigit: plainNumberKeySelectionEnabled)
    }

    /// Shortcut text shown on the trailing edge of `row` when it is an active digit target.
    public func shortcutLabel(for row: PanelRow) -> String? {
        shortcut(for: row)?.label
    }

    // MARK: - Lifecycle

    /// Resets everything for a fresh presentation.
    public func prepareForDisplay(mode: PanelMode) {
        self.mode = mode
        searchText = ""
        searchResults = nil
        expandedFoldGroupIndex = nil
        expandedFoldClips = []
        expandedSnippetGroupId = nil
        pendingSnippetSave = nil
        snippetSaveTitle = ""
        snippetSaveGroupID = nil
        selectedIndex = 0
        lastError = nil
        requestFocus()
        rebuildRows()
    }

    public func requestFocus() {
        focusRequestID &+= 1
    }

    // MARK: - Data input

    /// Replaces the overview; reloads the expanded Fold Group when its range moved. While a
    /// search is active the results are re-queried so a deleted or pinned Clip leaves the list.
    public func apply(overview: HistoryOverview) {
        let previous = self.overview
        self.overview = overview
        if let index = expandedFoldGroupIndex {
            let before = previous?.foldGroups.first { $0.index == index }
            let after = overview.foldGroups.first { $0.index == index }
            if let after {
                if before != after {
                    loadFoldGroupClips(index)
                }
            } else {
                expandedFoldGroupIndex = nil
                expandedFoldClips = []
            }
        }
        if isSearching { runSearch() }
        rebuildRows()
    }

    /// Replaces the Snippet Groups and Snippets; a running search is re-queried the same way.
    public func apply(snippetGroups: [SnippetGroup], snippets: [SnippetSummary]) {
        self.snippetGroups = snippetGroups
        snippetSummaries = snippets
        if let id = expandedSnippetGroupId, !snippetGroups.contains(where: { $0.id == id }) {
            expandedSnippetGroupId = nil
        }
        if isSearching { runSearch() }
        rebuildRows()
    }

    public func setSearchText(_ text: String) {
        guard text != searchText else { return }
        searchText = text
        if isSearching {
            expandedFoldGroupIndex = nil
            expandedFoldClips = []
            expandedSnippetGroupId = nil
        }
        runSearch()
        rebuildRows()
    }

    private func runSearch() {
        guard isSearching else {
            searchResults = nil
            return
        }
        do {
            switch mode {
            case .history:
                searchResults = try dataSource.searchClips(trimmedSearch)
            case .snippets:
                searchResults = try dataSource.searchSnippets(trimmedSearch)
            }
        } catch {
            lastError = error.localizedDescription
            searchResults = nil
        }
    }

    // MARK: - Mode

    public func switchMode(_ newMode: PanelMode) {
        guard mode != newMode else { return }
        mode = newMode
        expandedSnippetGroupId = nil
        runSearch()
        selectedIndex = 0
        rebuildRows()
    }

    public func toggleMode() {
        switchMode(mode == .history ? .snippets : .history)
    }

    // MARK: - Groups

    public func expandFoldGroup(_ index: UInt32) {
        guard overview?.foldGroups.contains(where: { $0.index == index }) == true else { return }
        expandedFoldGroupIndex = index
        loadFoldGroupClips(index)
        rebuildRows()
    }

    public func collapseFoldGroup() {
        guard expandedFoldGroupIndex != nil else { return }
        expandedFoldGroupIndex = nil
        expandedFoldClips = []
        rebuildRows()
    }

    public func toggleFoldGroup(_ index: UInt32) {
        expandedFoldGroupIndex == index ? collapseFoldGroup() : expandFoldGroup(index)
    }

    private func loadFoldGroupClips(_ index: UInt32) {
        do {
            expandedFoldClips = try dataSource.foldGroupClips(index)
        } catch {
            lastError = error.localizedDescription
            expandedFoldClips = []
        }
    }

    public func expandSnippetGroup(_ id: String) {
        expandedSnippetGroupId = id
        rebuildRows()
    }

    public func collapseSnippetGroup() {
        guard expandedSnippetGroupId != nil else { return }
        expandedSnippetGroupId = nil
        rebuildRows()
    }

    public func toggleSnippetGroup(_ id: String) {
        expandedSnippetGroupId == id ? collapseSnippetGroup() : expandSnippetGroup(id)
    }

    // MARK: - Selection

    public func select(index: Int) {
        guard rows.indices.contains(index), index != selectedIndex else { return }
        selectedIndex = index
    }

    public func moveSelection(_ delta: Int) {
        selectedIndex = min(max(selectedIndex + delta, 0), max(rows.count - 1, 0))
    }

    // MARK: - Rows

    private func rebuildRows() {
        let previousID = selectedRow?.id
        rows = computeRows()
        if let previousID, let index = rows.firstIndex(where: { $0.id == previousID }) {
            selectedIndex = index
        } else {
            selectedIndex = min(max(selectedIndex, 0), max(rows.count - 1, 0))
        }
    }

    private func computeRows() -> [PanelRow] {
        if isSearching {
            let results = searchResults ?? Self.emptyResults
            switch mode {
            case .history:
                return results.clips.map { .searchClip($0) } + results.snippets.map { .searchSnippet($0) }
            case .snippets:
                return results.snippets.map { .searchSnippet($0) }
            }
        }
        switch mode {
        case .history:
            guard let overview else { return [] }
            var rows = overview.pinned.map { PanelRow.pinned($0) }
            rows += overview.visibleHistory.enumerated().map { .recent($1, slot: $0 + 1) }
            for group in overview.foldGroups {
                rows.append(.foldGroup(group))
                if group.index == expandedFoldGroupIndex {
                    rows += expandedFoldClips.enumerated().map { .foldedClip($1, slot: $0 + 1) }
                }
            }
            return rows
        case .snippets:
            return snippetRows()
        }
    }

    private func snippetRows() -> [PanelRow] {
        let byGroup = Dictionary(grouping: snippetSummaries, by: \.groupId)
            .mapValues { $0.sorted { $0.order < $1.order } }
        var rows: [PanelRow] = []
        var seen = Set<String>()
        for group in snippetGroups {
            seen.insert(group.id)
            rows.append(.snippetGroup(group))
            if group.id == expandedSnippetGroupId {
                rows += (byGroup[group.id] ?? []).map { .snippet($0) }
            }
        }
        // Snippets whose group is missing from the group list still get a header.
        for (groupId, snippets) in byGroup.sorted(by: { $0.key < $1.key }) where !seen.contains(groupId) {
            let header = SnippetGroup(
                id: groupId,
                name: snippets.first?.groupName ?? groupId,
                dirName: "",
                order: .max,
                enabled: true,
                snippetCount: UInt32(snippets.count)
            )
            rows.append(.snippetGroup(header))
            if groupId == expandedSnippetGroupId {
                rows += snippets.map { .snippet($0) }
            }
        }
        return rows
    }

    // MARK: - Keyboard routing

    /// Routes a key. While the "Save as Snippet" form is open only Esc is handled here; the
    /// form receives every other event.
    @discardableResult
    public func handle(_ key: PanelKey) -> [PanelEffect] {
        if pendingSnippetSave != nil {
            if key == .escape { cancelSnippetSave() }
            return []
        }
        switch key {
        case .up:
            moveSelection(-1)
        case .down:
            moveSelection(1)
        case .left:
            collapseExpandedGroup(selectingHeader: true)
        case .right:
            expandSelectedGroup(selectingFirstChild: true)
        case .enter:
            return activate(clipboardOnly: false)
        case .optionEnter:
            return activate(clipboardOnly: true)
        case .escape:
            return escape()
        case .tab:
            toggleMode()
        case .space:
            return selectedSelection.map { [.preview($0)] } ?? []
        case .digit(let digit):
            guard plainNumberKeySelectionEnabled else { return [] }
            return quickPaste(digit: digit)
        case .commandDigit(let digit):
            return quickPaste(digit: digit)
        case .commandP:
            return selectedRow?.clip.map { [.togglePin(relativePath: $0.relativePath)] } ?? []
        case .commandS:
            return beginSnippetSave()
        case .commandDelete, .optionDelete:
            return selectedSelection.map { [.delete($0)] } ?? []
        }
        return []
    }

    /// Esc level 1: clear the search (which restores the folded view).
    /// Level 2: collapse the expanded group. Level 3: close the panel.
    private func escape() -> [PanelEffect] {
        if isSearching {
            setSearchText("")
            return []
        }
        if expandedFoldGroupIndex != nil || expandedSnippetGroupId != nil {
            collapseExpandedGroup(selectingHeader: true)
            return []
        }
        return [.closePanel]
    }

    private func activate(clipboardOnly: Bool) -> [PanelEffect] {
        guard let row = selectedRow else { return [] }
        switch row {
        case .foldGroup(let group):
            toggleFoldGroup(group.index)
        case .snippetGroup(let group):
            toggleSnippetGroup(group.id)
        default:
            guard let selection = selection(for: row) else { return [] }
            return [.paste(selection, clipboardOnly: clipboardOnly)]
        }
        return []
    }

    /// `0` selects slot 10. With a Fold Group expanded the digits pick inside that group.
    private func quickPaste(digit: Int) -> [PanelEffect] {
        guard !isSearching, mode == .history else { return [] }
        let slot = digit == 0 ? 10 : digit
        let clips = digitTargetClips
        guard clips.indices.contains(slot - 1) else { return [] }
        let clip = clips[slot - 1]
        if let index = rows.firstIndex(where: { $0.id == PanelRow.recent(clip, slot: 1).id }) {
            selectedIndex = index
        }
        return [.paste(.clip(relativePath: clip.relativePath), clipboardOnly: false)]
    }

    private func beginSnippetSave() -> [PanelEffect] {
        guard let clip = selectedRow?.clip, clip.kind == .text else { return [] }
        pendingSnippetSave = clip
        snippetSaveTitle = Self.suggestedTitle(for: clip)
        snippetSaveGroupID = snippetGroups.first { $0.id == Self.defaultGroupID }?.id ?? snippetGroups.first?.id
        return []
    }

    public func cancelSnippetSave() {
        pendingSnippetSave = nil
        snippetSaveTitle = ""
        snippetSaveGroupID = nil
        requestFocus()
    }

    /// First non-empty line, cut to 60 characters.
    public static func suggestedTitle(for clip: ClipSummary) -> String {
        let line = clip.previewText
            .split(whereSeparator: \.isNewline)
            .first { !$0.trimmingCharacters(in: .whitespaces).isEmpty }?
            .trimmingCharacters(in: .whitespaces) ?? ""
        guard !line.isEmpty else { return "未命名片段" }
        return String(line.prefix(60))
    }

    /// The core's default group.
    nonisolated public static let defaultGroupID = "__uncategorized__"
    nonisolated public static let uncategorizedGroupDisplayName = "未分组"
    nonisolated public static let defaultCreatedGroupName = "默认片段"

    nonisolated public static func displayName(forGroupID id: String, rawName: String) -> String {
        id == defaultGroupID ? uncategorizedGroupDisplayName : rawName
    }

    // MARK: - Group helpers

    private func collapseExpandedGroup(selectingHeader: Bool) {
        if let index = expandedFoldGroupIndex {
            let header = foldHeaderIndex(index)
            collapseFoldGroup()
            if selectingHeader, let header { selectedIndex = min(header, max(rows.count - 1, 0)) }
        } else if expandedSnippetGroupId != nil {
            let header = snippetHeaderIndex(expandedSnippetGroupId!)
            collapseSnippetGroup()
            if selectingHeader, let header { selectedIndex = min(header, max(rows.count - 1, 0)) }
        }
    }

    private func expandSelectedGroup(selectingFirstChild: Bool) {
        guard let row = selectedRow else { return }
        switch row {
        case .foldGroup(let group):
            guard expandedFoldGroupIndex != group.index else { return }
            expandFoldGroup(group.index)
            if selectingFirstChild, let header = foldHeaderIndex(group.index), header + 1 < rows.count {
                selectedIndex = header + 1
            }
        case .snippetGroup(let group):
            guard expandedSnippetGroupId != group.id else { return }
            expandSnippetGroup(group.id)
            if selectingFirstChild, let header = snippetHeaderIndex(group.id), header + 1 < rows.count {
                selectedIndex = header + 1
            }
        default:
            break
        }
    }

    /// Index of the Fold Group header in `rows`; the group's clips follow it.
    public func foldHeaderIndex(_ index: UInt32) -> Int? {
        rows.firstIndex { if case .foldGroup(let group) = $0 { return group.index == index }; return false }
    }

    public func snippetHeaderIndex(_ id: String) -> Int? {
        rows.firstIndex { if case .snippetGroup(let group) = $0 { return group.id == id }; return false }
    }
}

public extension SnippetGroup {
    var displayName: String {
        PanelNavigationState.displayName(forGroupID: id, rawName: name)
    }
}

/// Pure formatting helpers for compact single-line rows in the floating panel.
public enum PanelRowPresentation {
    /// Single-line primary text for a clip row; supplies a readable placeholder for images.
    public static func clipPrimaryText(for clip: ClipSummary) -> String {
        let normalized = singleLine(clip.previewText)
        if clip.kind == .image {
            if !normalized.isEmpty { return normalized }
            if let width = clip.imageWidth, let height = clip.imageHeight, width > 0, height > 0 {
                return "图片 \(width)×\(height)"
            }
            return "图片"
        }
        return normalized.isEmpty ? clip.previewText : normalized
    }

    /// Single-line snippet body preview when distinct from the title and non-empty.
    public static func snippetBodyPreview(body: String?, title: String, maxLength: Int = 80) -> String? {
        guard let body, maxLength > 0 else { return nil }
        let normalized = singleLine(body)
        guard !normalized.isEmpty, normalized != singleLine(title) else { return nil }
        if normalized.count <= maxLength { return normalized }
        return String(normalized.prefix(maxLength))
    }

    /// Weak trailing metadata tag: source app for clips, owning group name for search snippets.
    public static func trailingTag(for row: PanelRow, groupName: String?) -> String? {
        if let clip = row.clip {
            guard let appName = clip.sourceAppName?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !appName.isEmpty
            else {
                return nil
            }
            return appName
        }
        if case .searchSnippet(let snippet) = row {
            let resolved = (groupName ?? PanelNavigationState.displayName(
                forGroupID: snippet.groupId,
                rawName: snippet.groupName
            )).trimmingCharacters(in: .whitespacesAndNewlines)
            return resolved.isEmpty ? nil : resolved
        }
        return nil
    }

    private static func singleLine(_ text: String) -> String {
        text.components(separatedBy: .whitespacesAndNewlines)
            .filter { !$0.isEmpty }
            .joined(separator: " ")
    }
}
