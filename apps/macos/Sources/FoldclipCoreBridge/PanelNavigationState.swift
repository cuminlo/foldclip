import Foundation
import Observation

public enum PanelMode: String, CaseIterable, Hashable, Sendable {
    case history
    case snippets
}

/// Currently open group in the side flyout panel.
public enum ActiveFlyoutGroup: Equatable, Hashable, Sendable {
    case foldGroup(UInt32)
    case snippetGroup(String)

    public var headerRowID: String {
        switch self {
        case .foldGroup(let index): return "fold:\(index)"
        case .snippetGroup(let id): return "snippetGroup:\(id)"
        }
    }
}

/// Which list currently owns keyboard navigation.
public enum PanelFocusTarget: Equatable, Hashable, Sendable {
    case mainList
    case flyout
}

/// One line of the panel list. Only summaries travel through rows; full text and images are
/// loaded by the preview / paste code paths alone.
public enum PanelRow: Hashable, Identifiable {
    case pinned(ClipSummary)
    /// Recent History Clip; `slot` is 1-based and renders as `1…9, 0`.
    case recent(ClipSummary, slot: Int)
    /// Header of a Fold Group.
    case foldGroup(FoldGroup)
    /// Clip inside an active Fold Group flyout; `slot` is 1-based within the group.
    case foldedClip(ClipSummary, slot: Int)
    case searchClip(ClipSummary)
    case searchSnippet(SnippetSummary)
    /// Header of a Snippet Group.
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
    /// Non-blocking informational toast (e.g. unsupported action on a File Clip).
    case showNotice(String)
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

/// Keyboard state machine of the floating panel: mode, search, main-list / side-flyout dual
/// focus, Esc fallback levels and command routing. Pure logic — core access happens through the
/// injected `DataSource` (search and Fold Group loads only).
@MainActor
@Observable
public final class PanelNavigationState {
    /// Synchronous core reads. Search runs on every keystroke; Fold Group clips are read
    /// when a group opens in the flyout.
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
    public private(set) var searchResults: SearchResults?
    public var plainNumberKeySelectionEnabled = false
    /// Raw search field text.
    public private(set) var searchText = ""
    public private(set) var selectedIndex = 0
    public private(set) var activeFlyoutGroup: ActiveFlyoutGroup?
    public private(set) var flyoutRows: [PanelRow] = []
    public private(set) var flyoutSelectedIndex = 0
    public private(set) var focusTarget: PanelFocusTarget = .mainList
    public private(set) var rows: [PanelRow] = []
    /// Text clip waiting in the "Save as Snippet" form.
    public private(set) var pendingSnippetSave: ClipSummary?
    public var snippetSaveTitle = ""
    public var snippetSaveGroupID: String?
    /// Incremented to ask the view to focus the search field.
    public var focusRequestID = 0
    /// Incremented only when selection moves via keyboard/programmatic navigation (never hover).
    public private(set) var selectionScrollRequestID = 0
    /// Incremented only when flyout selection moves via keyboard/programmatic navigation (never hover).
    public private(set) var flyoutScrollRequestID = 0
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

    public var isFlyoutOpen: Bool {
        activeFlyoutGroup != nil && !flyoutRows.isEmpty
    }

    public var expandedFoldGroupIndex: UInt32? {
        if case .foldGroup(let index) = activeFlyoutGroup { return index }
        return nil
    }

    public var expandedSnippetGroupId: String? {
        if case .snippetGroup(let id) = activeFlyoutGroup { return id }
        return nil
    }

    public var expandedFoldClips: [ClipSummary] {
        guard case .foldGroup = activeFlyoutGroup else { return [] }
        return flyoutRows.compactMap(\.clip)
    }

    public var selectedRow: PanelRow? {
        rows.indices.contains(selectedIndex) ? rows[selectedIndex] : nil
    }

    /// Whether the main-list row at `index` renders the selected highlight. The main list
    /// highlights at most one row: `selectedIndex` while the main list owns focus, or the
    /// open flyout's group header while the flyout owns focus.
    public func isMainRowHighlighted(at index: Int) -> Bool {
        guard rows.indices.contains(index) else { return false }
        switch focusTarget {
        case .mainList:
            return index == selectedIndex
        case .flyout:
            return rows[index].id == activeFlyoutGroup?.headerRowID
        }
    }

    public var selectedFlyoutRow: PanelRow? {
        flyoutRows.indices.contains(flyoutSelectedIndex) ? flyoutRows[flyoutSelectedIndex] : nil
    }

    public var activeRow: PanelRow? {
        focusTarget == .flyout ? selectedFlyoutRow : selectedRow
    }

    public var activeSelection: PanelSelection? {
        selection(for: activeRow)
    }

    public func clip(forRelativePath relativePath: String) -> ClipSummary? {
        rows.first(where: { $0.clip?.relativePath == relativePath })?.clip
            ?? flyoutRows.first(where: { $0.clip?.relativePath == relativePath })?.clip
    }

    public func row(for selection: PanelSelection) -> PanelRow? {
        rows.first(where: { self.selection(for: $0) == selection })
            ?? flyoutRows.first(where: { self.selection(for: $0) == selection })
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
        closeFlyout(selectingHeader: false)
        pendingSnippetSave = nil
        snippetSaveTitle = ""
        snippetSaveGroupID = nil
        selectedIndex = 0
        lastError = nil
        requestFocus()
        rebuildRows()
        selectionScrollRequestID &+= 1
    }

    public func requestFocus() {
        focusRequestID &+= 1
    }

    // MARK: - Data input

    /// Replaces the overview; reloads the open Fold Group flyout when its range moved. While a
    /// search is active the results are re-queried so a deleted or pinned Clip leaves the list.
    public func apply(overview: HistoryOverview) {
        let previous = self.overview
        self.overview = overview
        if case .foldGroup(let index) = activeFlyoutGroup {
            let before = previous?.foldGroups.first { $0.index == index }
            let after = overview.foldGroups.first { $0.index == index }
            if after != nil {
                if before != after || previous != overview {
                    let clips = loadFoldGroupClips(index)
                    refreshFlyoutRows(clips.enumerated().map { .foldedClip($1, slot: $0 + 1) })
                }
            } else {
                closeFlyout(selectingHeader: false)
            }
        }
        runSearchAndRebuildRows()
    }

    /// Replaces the Snippet Groups and Snippets; refreshes any open Snippet Group flyout and
    /// re-queries a running search.
    public func apply(snippetGroups: [SnippetGroup], snippets: [SnippetSummary]) {
        self.snippetGroups = snippetGroups
        snippetSummaries = snippets
        if case .snippetGroup(let id) = activeFlyoutGroup {
            refreshFlyoutRows(snippetsForGroup(id).map { .snippet($0) })
        }
        runSearchAndRebuildRows()
    }

    private func refreshFlyoutRows(_ newRows: [PanelRow]) {
        guard !newRows.isEmpty else {
            closeFlyout(selectingHeader: false)
            return
        }
        let previousID = selectedFlyoutRow?.id
        let previousIndex = flyoutSelectedIndex
        flyoutRows = newRows
        if let previousID, let matched = flyoutRows.firstIndex(where: { $0.id == previousID }) {
            flyoutSelectedIndex = matched
        } else {
            flyoutSelectedIndex = min(max(previousIndex, 0), flyoutRows.count - 1)
        }
    }

    public func setSearchText(_ text: String) {
        guard text != searchText else { return }
        searchText = text
        if isSearching {
            closeFlyout(selectingHeader: false)
        }
        runSearchAndRebuildRows()
        selectionScrollRequestID &+= 1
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

    private func runSearchAndRebuildRows() {
        if isSearching {
            let signpost = PerfSignposts.beginSearch()
            defer { PerfSignposts.endSearch(signpost) }
            runSearch()
            rebuildRows()
        } else {
            runSearch()
            rebuildRows()
        }
    }

    // MARK: - Mode

    public func switchMode(_ newMode: PanelMode) {
        guard mode != newMode else { return }
        mode = newMode
        closeFlyout(selectingHeader: false)
        selectedIndex = 0
        runSearchAndRebuildRows()
        selectionScrollRequestID &+= 1
    }

    public func toggleMode() {
        switchMode(mode == .history ? .snippets : .history)
    }

    // MARK: - Groups & Flyout

    /// Opens `index` in the side flyout idempotently (never toggles closed).
    public func openFoldGroup(_ index: UInt32, focusFlyout: Bool = false) {
        guard overview?.foldGroups.contains(where: { $0.index == index }) == true else { return }
        if activeFlyoutGroup == .foldGroup(index) {
            focusExistingFlyoutIfNeeded(focusFlyout)
            return
        }
        let clips = loadFoldGroupClips(index)
        populateFlyout(
            for: .foldGroup(index),
            rows: clips.enumerated().map { .foldedClip($1, slot: $0 + 1) },
            focusFlyout: focusFlyout
        )
    }

    /// Opens `id` in the side flyout idempotently (never toggles closed).
    public func openSnippetGroup(_ id: String, focusFlyout: Bool = false) {
        let groupSnippets = snippetsForGroup(id)
        if activeFlyoutGroup == .snippetGroup(id) {
            guard !groupSnippets.isEmpty else {
                closeFlyout(selectingHeader: false)
                return
            }
            focusExistingFlyoutIfNeeded(focusFlyout)
            return
        }
        populateFlyout(
            for: .snippetGroup(id),
            rows: groupSnippets.map { .snippet($0) },
            focusFlyout: focusFlyout
        )
    }

    /// Opens the group header at `index` in the side flyout; returns `true` when `index` is a group header.
    @discardableResult
    public func openGroup(at index: Int, focusFlyout: Bool) -> Bool {
        guard rows.indices.contains(index) else { return false }
        return openGroup(row: rows[index], focusFlyout: focusFlyout)
    }

    @discardableResult
    private func openGroup(row: PanelRow, focusFlyout: Bool) -> Bool {
        switch row {
        case .foldGroup(let group):
            openFoldGroup(group.index, focusFlyout: focusFlyout)
            return true
        case .snippetGroup(let group):
            openSnippetGroup(group.id, focusFlyout: focusFlyout)
            return true
        default:
            return false
        }
    }

    private func focusExistingFlyoutIfNeeded(_ focusFlyout: Bool) {
        if focusFlyout && !flyoutRows.isEmpty {
            focusTarget = .flyout
            flyoutSelectedIndex = 0
            flyoutScrollRequestID &+= 1
        }
    }

    private func populateFlyout(for group: ActiveFlyoutGroup, rows newRows: [PanelRow], focusFlyout: Bool) {
        guard !newRows.isEmpty else {
            closeFlyout(selectingHeader: false)
            return
        }
        activeFlyoutGroup = group
        flyoutRows = newRows
        flyoutSelectedIndex = 0
        flyoutScrollRequestID &+= 1
        focusTarget = focusFlyout ? .flyout : .mainList
    }

    public func closeFlyout(selectingHeader: Bool = true) {
        guard let active = activeFlyoutGroup else {
            focusTarget = .mainList
            return
        }
        activeFlyoutGroup = nil
        flyoutRows = []
        flyoutSelectedIndex = 0
        focusTarget = .mainList
        if selectingHeader, let index = rows.firstIndex(where: { $0.id == active.headerRowID }) {
            selectedIndex = index
            selectionScrollRequestID &+= 1
        }
    }

    private func loadFoldGroupClips(_ index: UInt32) -> [ClipSummary] {
        do {
            return try dataSource.foldGroupClips(index)
        } catch {
            lastError = error.localizedDescription
            return []
        }
    }

    private func snippetsForGroup(_ id: String) -> [SnippetSummary] {
        snippetSummaries
            .filter { $0.groupId == id }
            .sorted { $0.order < $1.order }
    }

    // MARK: - Selection

    public func select(index: Int, focusMainList: Bool = false) {
        guard rows.indices.contains(index) else { return }
        if focusMainList {
            focusTarget = .mainList
        }
        if index != selectedIndex {
            selectedIndex = index
        }
    }

    public func moveSelection(_ delta: Int) {
        guard !rows.isEmpty else {
            selectedIndex = 0
            return
        }
        selectedIndex = min(max(selectedIndex + delta, 0), rows.count - 1)
        selectionScrollRequestID &+= 1
    }

    public func selectFlyout(index: Int, focusFlyout: Bool = false) {
        guard flyoutRows.indices.contains(index) else { return }
        flyoutSelectedIndex = index
        if focusFlyout {
            focusTarget = .flyout
        }
    }

    public func moveFlyoutSelection(_ delta: Int) {
        guard !flyoutRows.isEmpty else { return }
        flyoutSelectedIndex = min(max(flyoutSelectedIndex + delta, 0), flyoutRows.count - 1)
        flyoutScrollRequestID &+= 1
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
            if focusTarget == .flyout {
                moveFlyoutSelection(-1)
            } else {
                if activeFlyoutGroup != nil { closeFlyout(selectingHeader: false) }
                moveSelection(-1)
            }
        case .down:
            if focusTarget == .flyout {
                moveFlyoutSelection(1)
            } else {
                if activeFlyoutGroup != nil { closeFlyout(selectingHeader: false) }
                moveSelection(1)
            }
        case .left:
            if activeFlyoutGroup != nil {
                closeFlyout(selectingHeader: true)
            }
        case .right:
            if focusTarget == .mainList {
                openSelectedGroupIntoFlyout()
            }
        case .enter:
            return activate(clipboardOnly: false)
        case .optionEnter:
            return activate(clipboardOnly: true)
        case .escape:
            return escape()
        case .tab:
            toggleMode()
        case .space:
            return activeSelection.map { [.preview($0)] } ?? []
        case .digit(let digit):
            guard plainNumberKeySelectionEnabled else { return [] }
            return quickPaste(digit: digit)
        case .commandDigit(let digit):
            return quickPaste(digit: digit)
        case .commandP:
            return activeRow?.clip.map { [.togglePin(relativePath: $0.relativePath)] } ?? []
        case .commandS:
            return beginSnippetSave()
        case .commandDelete, .optionDelete:
            return activeSelection.map { [.delete($0)] } ?? []
        }
        return []
    }

    /// Esc level 1: clear the search (which restores the folded view).
    /// Level 2: close the open flyout and return focus to its header. Level 3: close the panel.
    private func escape() -> [PanelEffect] {
        if isSearching {
            setSearchText("")
            return []
        }
        if activeFlyoutGroup != nil {
            closeFlyout(selectingHeader: true)
            return []
        }
        return [.closePanel]
    }

    private func activate(clipboardOnly: Bool) -> [PanelEffect] {
        if focusTarget == .flyout {
            guard let selection = selection(for: selectedFlyoutRow) else { return [] }
            return [.paste(selection, clipboardOnly: clipboardOnly)]
        }
        guard let row = selectedRow else { return [] }
        if openGroup(row: row, focusFlyout: true) {
            return []
        }
        guard let selection = selection(for: row) else { return [] }
        return [.paste(selection, clipboardOnly: clipboardOnly)]
    }

    /// `0` selects slot 10. With a Fold Group flyout open the digits pick inside that flyout.
    private func quickPaste(digit: Int) -> [PanelEffect] {
        guard !isSearching, mode == .history else { return [] }
        let slot = digit == 0 ? 10 : digit
        let clips = digitTargetClips
        guard clips.indices.contains(slot - 1) else { return [] }
        let clip = clips[slot - 1]
        if expandedFoldGroupIndex != nil {
            if let index = flyoutRows.firstIndex(where: { $0.clip?.relativePath == clip.relativePath }) {
                flyoutSelectedIndex = index
                flyoutScrollRequestID &+= 1
            }
        } else if let index = rows.firstIndex(where: { $0.id == PanelRow.recent(clip, slot: 1).id }) {
            selectedIndex = index
            selectionScrollRequestID &+= 1
        }
        return [.paste(.clip(relativePath: clip.relativePath), clipboardOnly: false)]
    }

    private func beginSnippetSave() -> [PanelEffect] {
        guard let clip = activeRow?.clip else { return [] }
        if clip.kind == .file {
            return [.showNotice("文件条目仅存本机，不支持转存为片段")]
        }
        guard clip.kind == .text else { return [] }
        if activeFlyoutGroup != nil {
            closeFlyout(selectingHeader: true)
        }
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
        guard !line.isEmpty else { return placeholderSnippetTitle() }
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

    private func openSelectedGroupIntoFlyout() {
        guard let row = selectedRow else { return }
        _ = openGroup(row: row, focusFlyout: true)
    }

    /// Index of the Fold Group header in `rows`.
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
    /// Formatted 1-based inclusive range label for a Fold Group (e.g. `11–20`).
    public static func foldGroupLabel(for group: FoldGroup) -> String {
        "\(group.startRank)–\(group.endRank)"
    }

    /// Single-line primary text for a clip row; supplies a readable placeholder for images and files.
    public static func clipPrimaryText(for clip: ClipSummary) -> String {
        let normalized = singleLine(clip.previewText)
        switch clip.kind {
        case .image:
            if !normalized.isEmpty { return normalized }
            if let width = clip.imageWidth, let height = clip.imageHeight, width > 0, height > 0 {
                return "图片 \(width)×\(height)"
            }
            return "图片"
        case .file:
            if !normalized.isEmpty { return normalized }
            if let firstPath = clip.firstFilePath, !firstPath.isEmpty {
                let name = (firstPath as NSString).lastPathComponent
                let count = Int(clip.fileCount ?? 1)
                if count <= 1 {
                    return name.isEmpty ? firstPath : name
                }
                return "\(name.isEmpty ? firstPath : name) 等 \(count) 个文件"
            }
            return "文件"
        case .text:
            return normalized.isEmpty ? clip.previewText : normalized
        }
    }

    /// Weak parent directory name for single-file `File Clip` rows.
    public static func clipSecondaryPathHint(for clip: ClipSummary) -> String? {
        guard clip.kind == .file,
              (clip.fileCount ?? 1) <= 1,
              let firstPath = clip.firstFilePath,
              !firstPath.isEmpty
        else {
            return nil
        }
        let parent = (firstPath as NSString).deletingLastPathComponent
        guard !parent.isEmpty, parent != firstPath else { return nil }
        let parentName = (parent as NSString).lastPathComponent
        if parentName.isEmpty || parentName == "/" {
            return parent
        }
        return parentName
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
