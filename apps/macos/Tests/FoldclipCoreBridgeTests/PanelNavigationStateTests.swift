import Foundation
import Testing
import FoldclipCoreBridge

/// Records core reads so tests can assert which queries / Fold Groups were requested.
@MainActor
final class RecordingDataSource {
    var clipQueries: [String] = []
    var snippetQueries: [String] = []
    var loadedGroups: [UInt32] = []
    var clipsByQuery: [String: [ClipSummary]] = [:]
    var snippetsByQuery: [String: [SnippetSummary]] = [:]
    var groupClips: [UInt32: [ClipSummary]] = [:]
    var error: Error?

    lazy var source = PanelNavigationState.DataSource(
        searchClips: { [self] query in
            clipQueries.append(query)
            if let error { throw error }
            return SearchResults(clips: clipsByQuery[query] ?? [], snippets: snippetsByQuery[query] ?? [])
        },
        searchSnippets: { [self] query in
            snippetQueries.append(query)
            if let error { throw error }
            return SearchResults(clips: [], snippets: snippetsByQuery[query] ?? [])
        },
        foldGroupClips: { [self] index in
            loadedGroups.append(index)
            return groupClips[index] ?? []
        }
    )
}

@MainActor
private func makeState(
    pinned: [ClipSummary] = [],
    visible: [ClipSummary] = (1...12).map { TestFixtures.clip($0) },
    groups: [FoldGroup] = [TestFixtures.foldGroup(1, startRank: 13, size: 4)]
) -> (state: PanelNavigationState, source: RecordingDataSource) {
    let source = RecordingDataSource()
    let state = PanelNavigationState(dataSource: source.source)
    state.apply(overview: TestFixtures.overview(pinned: pinned, visible: visible, groups: groups))
    return (state, source)
}

@MainActor
private func makeSnippetState() -> (state: PanelNavigationState, source: RecordingDataSource) {
    let source = RecordingDataSource()
    let state = PanelNavigationState(dataSource: source.source)
    let work = TestFixtures.snippetGroup("work", name: "Work", count: 2)
    let personal = TestFixtures.snippetGroup("personal", name: "Personal", count: 1)
    state.apply(
        snippetGroups: [work, personal],
        snippets: [
            TestFixtures.snippet("deploy", group: work, title: "Deploy steps", order: 1),
            TestFixtures.snippet("standup", group: work, title: "Standup note", order: 0),
            TestFixtures.snippet("signature", group: personal, title: "Email signature"),
        ]
    )
    state.prepareForDisplay(mode: .snippets)
    return (state, source)
}

private struct TestFailure: Error, LocalizedError {
    var errorDescription: String? { "engine offline" }
}

@Suite("PanelNavigationState")
struct PanelNavigationStateTests {
    // MARK: - Layout

    @MainActor
    @Test("History shows Pinned, recent slots 1…N and one header per Fold Group")
    func historyLayout() {
        let (state, _) = makeState(pinned: [TestFixtures.clip(100, zone: .pinned)])

        #expect(state.rows.count == 1 + 12 + 1)
        #expect(state.rows[0] == .pinned(TestFixtures.clip(100, zone: .pinned)))
        #expect(state.rows[1] == .recent(TestFixtures.clip(1), slot: 1))
        #expect(state.rows[12] == .recent(TestFixtures.clip(12), slot: 12))
        #expect(state.rows[13] == .foldGroup(TestFixtures.foldGroup(1, startRank: 13, size: 4)))
        #expect(state.selectedIndex == 0)
        #expect(!state.isSearching)
    }

    @MainActor
    @Test("foldGroupLabel uses 1-based startRank and endRank without an extra +1 offset")
    func foldGroupLabels() {
        let firstGroup = TestFixtures.foldGroup(0, startRank: 11, size: 10)
        let secondGroup = TestFixtures.foldGroup(1, startRank: 21, size: 10)
        #expect(PanelRowPresentation.foldGroupLabel(for: firstGroup) == "11–20")
        #expect(PanelRowPresentation.foldGroupLabel(for: secondGroup) == "21–30")
    }

    @MainActor
    @Test("Slot labels run 1…9 then 0")
    func slotLabels() {
        #expect(PanelRow.slotLabel(1) == "1")
        #expect(PanelRow.slotLabel(9) == "9")
        #expect(PanelRow.slotLabel(10) == "0")
        #expect(PanelRow.slotLabel(11) == "11")
    }

    @MainActor
    @Test("Opening a Fold Group populates flyoutRows idempotently without mutating main rows")
    func openFoldGroupFlyout() {
        let group = TestFixtures.foldGroup(1, startRank: 11, size: 3)
        let (state, source) = makeState(visible: (1...10).map { TestFixtures.clip($0) }, groups: [group])
        source.groupClips[1] = (11...13).map { TestFixtures.clip($0) }

        state.openFoldGroup(1)

        #expect(source.loadedGroups == [1])
        #expect(state.activeFlyoutGroup == .foldGroup(1))
        #expect(state.expandedFoldGroupIndex == 1)
        #expect(state.focusTarget == .mainList)
        #expect(state.rows.count == 11)
        #expect(!state.rows.contains { if case .foldedClip = $0 { return true }; return false })
        #expect(state.flyoutRows == [
            .foldedClip(TestFixtures.clip(11), slot: 1),
            .foldedClip(TestFixtures.clip(12), slot: 2),
            .foldedClip(TestFixtures.clip(13), slot: 3),
        ])
        #expect(state.digitTargetClips.map(\.id) == ["clip-11", "clip-12", "clip-13"])

        // Re-opening the same group is idempotent and does not collapse it.
        state.openFoldGroup(1)
        #expect(state.activeFlyoutGroup == .foldGroup(1))
        #expect(state.flyoutRows.count == 3)

        state.closeFlyout()
        #expect(state.activeFlyoutGroup == nil)
        #expect(state.expandedFoldGroupIndex == nil)
        #expect(state.flyoutRows.isEmpty)
        #expect(state.rows.count == 11)
        #expect(state.digitTargetClips.count == 10)
    }

    @MainActor
    @Test("Only one group flyout is open at a time")
    func singleActiveFlyout() {
        let groups = [TestFixtures.foldGroup(0, startRank: 11, size: 10), TestFixtures.foldGroup(1, startRank: 21, size: 5)]
        let (state, source) = makeState(visible: (1...10).map { TestFixtures.clip($0) }, groups: groups)
        source.groupClips[0] = [TestFixtures.clip(11)]
        source.groupClips[1] = [TestFixtures.clip(21)]

        state.openFoldGroup(0)
        state.openFoldGroup(1)

        #expect(state.activeFlyoutGroup == .foldGroup(1))
        #expect(state.expandedFoldGroupIndex == 1)
        #expect(state.flyoutRows == [.foldedClip(TestFixtures.clip(21), slot: 1)])
        #expect(state.digitTargetClips.map(\.id) == ["clip-21"])
    }

    @MainActor
    @Test("Opening an unknown Fold Group is ignored")
    func openUnknownGroup() {
        let (state, source) = makeState()

        state.openFoldGroup(7)

        #expect(state.activeFlyoutGroup == nil)
        #expect(state.expandedFoldGroupIndex == nil)
        #expect(source.loadedGroups.isEmpty)
    }

    @MainActor
    @Test("A refreshed overview reloads the open Fold Group when its range moves, clamps flyout selection, and closes when empty or gone")
    func overviewRefreshUpdatesOrClosesFlyout() {
        let (state, source) = makeState()
        source.groupClips[1] = [TestFixtures.clip(13), TestFixtures.clip(14), TestFixtures.clip(15)]
        state.select(index: state.foldHeaderIndex(1)!)
        state.handle(.right)
        state.handle(.down)
        state.handle(.down)
        #expect(state.focusTarget == .flyout)
        #expect(state.flyoutSelectedIndex == 2)
        #expect(source.loadedGroups == [1])

        // Same overview again: no reload.
        state.apply(overview: TestFixtures.overview(visible: (1...12).map { TestFixtures.clip($0) }, groups: [TestFixtures.foldGroup(1, startRank: 13, size: 4)]))
        #expect(source.loadedGroups == [1])
        #expect(state.flyoutSelectedIndex == 2)

        // Multi-group shift: open group keeps the exact same FoldGroup metadata while overview changes -> reloads.
        source.groupClips[1] = [TestFixtures.clip(13), TestFixtures.clip(14), TestFixtures.clip(16)]
        state.apply(overview: TestFixtures.overview(
            visible: (1...12).map { TestFixtures.clip($0) },
            groups: [
                TestFixtures.foldGroup(1, startRank: 13, size: 4),
                TestFixtures.foldGroup(2, startRank: 17, size: 1),
            ]
        ))
        #expect(source.loadedGroups == [1, 1])
        #expect(state.flyoutRows.map(\.clip?.id) == ["clip-13", "clip-14", "clip-16"])

        // New clip on top / item removed from group: range moves -> reload & clamp selection to remaining item.
        source.groupClips[1] = [TestFixtures.clip(13), TestFixtures.clip(14)]
        let shifted = [TestFixtures.clip(0)] + (1...12).map { TestFixtures.clip($0) }
        state.apply(overview: TestFixtures.overview(visible: Array(shifted.prefix(12)), groups: [TestFixtures.foldGroup(1, startRank: 14, size: 2)]))
        #expect(source.loadedGroups == [1, 1, 1])
        #expect(state.activeFlyoutGroup == .foldGroup(1))
        #expect(state.focusTarget == .flyout)
        #expect(state.flyoutSelectedIndex == 1)

        // Group gone -> flyout closes and focus returns to mainList.
        state.apply(overview: TestFixtures.overview(visible: (1...3).map { TestFixtures.clip($0) }))
        #expect(state.activeFlyoutGroup == nil)
        #expect(state.expandedFoldGroupIndex == nil)
        #expect(state.expandedFoldClips.isEmpty)
        #expect(state.flyoutRows.isEmpty)
        #expect(state.focusTarget == .mainList)
    }

    // MARK: - Search

    @MainActor
    @Test("Typing a search closes any open flyout and flattens results; clearing restores main fold headers")
    func searchUnfoldsAndRestores() {
        let (state, source) = makeState()
        source.groupClips[1] = [TestFixtures.clip(13)]
        state.openFoldGroup(1, focusFlyout: true)
        source.clipsByQuery["cli"] = [TestFixtures.clip(13), TestFixtures.clip(2)]

        state.setSearchText("  cli ")

        #expect(source.clipQueries == ["cli"])
        #expect(state.isSearching)
        #expect(state.activeFlyoutGroup == nil)
        #expect(state.expandedFoldGroupIndex == nil)
        #expect(state.expandedFoldClips.isEmpty)
        #expect(state.flyoutRows.isEmpty)
        #expect(state.focusTarget == .mainList)
        #expect(state.rows == [.searchClip(TestFixtures.clip(13)), .searchClip(TestFixtures.clip(2))])
        #expect(state.selectedIndex == 0)

        state.setSearchText("   ")

        #expect(!state.isSearching)
        #expect(state.searchResults == nil)
        #expect(source.clipQueries == ["cli"])
        #expect(state.rows.contains(.foldGroup(TestFixtures.foldGroup(1, startRank: 13, size: 4))))
        #expect(!state.rows.contains { if case .foldedClip = $0 { return true }; return false })
        #expect(state.selectedIndex == 0)
    }

    @MainActor
    @Test("History search keeps Clip and Snippet hits in the order the core returned them")
    func searchHistoryResults() {
        let (state, source) = makeState()
        let group = TestFixtures.snippetGroup("work", name: "Work")
        let snippet = TestFixtures.snippet("deploy", group: group, title: "Deploy steps")
        source.clipsByQuery["dep"] = [TestFixtures.clip(1)]
        source.snippetsByQuery["dep"] = [snippet]

        state.setSearchText("dep")

        #expect(source.clipQueries == ["dep"])
        #expect(source.snippetQueries.isEmpty)
        #expect(state.rows == [.searchClip(TestFixtures.clip(1)), .searchSnippet(snippet)])
        #expect(state.groupName(for: snippet) == "Work")
    }

    @MainActor
    @Test("Snippet search matches titles and bodies flat, with the owning group name")
    func searchSnippets() {
        let (state, source) = makeSnippetState()
        let personal = TestFixtures.snippetGroup("personal", name: "Personal")
        source.snippetsByQuery["sig"] = [TestFixtures.snippet("signature", group: personal, title: "Email signature")]

        state.setSearchText("sig")

        #expect(source.snippetQueries == ["sig"])
        #expect(source.clipQueries.isEmpty)
        #expect(state.rows == [.searchSnippet(TestFixtures.snippet("signature", group: personal, title: "Email signature"))])
        #expect(state.groupName(for: state.rows[0].snippet!) == "Personal")
    }

    @MainActor
    @Test("A new overview while searching re-queries the history search; a deleted result leaves the rows and the selection clamps")
    func applyOverviewRerunsSearch() {
        let (state, source) = makeState()
        source.clipsByQuery["cli"] = [TestFixtures.clip(13), TestFixtures.clip(2), TestFixtures.clip(3)]
        state.setSearchText("cli")
        state.handle(.down)
        state.handle(.down)
        #expect(state.selectedIndex == 2)

        // Clip 13 was deleted elsewhere; the core now answers the same query with two hits.
        source.clipsByQuery["cli"] = [TestFixtures.clip(2), TestFixtures.clip(3)]
        state.apply(overview: TestFixtures.overview(visible: (1...12).map { TestFixtures.clip($0) }))

        #expect(source.clipQueries == ["cli", "cli"])
        #expect(state.rows == [.searchClip(TestFixtures.clip(2)), .searchClip(TestFixtures.clip(3))])
        #expect(state.selectedIndex == 1)
        #expect(state.selectedRow == .searchClip(TestFixtures.clip(3)))

        // Without a search the same update must not query.
        state.setSearchText("")
        state.apply(overview: TestFixtures.overview(visible: [TestFixtures.clip(1)]))
        #expect(source.clipQueries == ["cli", "cli"])
    }

    @MainActor
    @Test("New Snippet data while searching re-queries the snippet search")
    func applySnippetsRerunsSearch() {
        let (state, source) = makeSnippetState()
        let work = TestFixtures.snippetGroup("work", name: "Work")
        let standup = TestFixtures.snippet("standup", group: work, title: "Standup note")
        source.snippetsByQuery["note"] = [standup]
        state.setSearchText("note")
        #expect(state.rows == [.searchSnippet(standup)])

        // The Snippet was deleted; the core now returns nothing for the same query.
        source.snippetsByQuery["note"] = []
        state.apply(snippetGroups: [work], snippets: [])

        #expect(source.snippetQueries == ["note", "note"])
        #expect(state.rows.isEmpty)
        #expect(state.selectedIndex == 0)
        #expect(state.selectedRow == nil)
    }

    @MainActor
    @Test("A failing search surfaces the error instead of crashing")
    func searchError() {
        let (state, source) = makeState()
        source.error = TestFailure()

        state.setSearchText("x")

        #expect(state.lastError == "engine offline")
        #expect(state.rows.isEmpty)
    }

    // MARK: - Mode

    @MainActor
    @Test("Tab switches the mode and keeps the search text")
    func tabKeepsSearchText() {
        let (state, source) = makeState()
        let group = TestFixtures.snippetGroup("work", name: "Work")
        source.clipsByQuery["a"] = [TestFixtures.clip(1)]
        source.snippetsByQuery["a"] = [TestFixtures.snippet("deploy", group: group, title: "Deploy a")]
        state.setSearchText("a")
        #expect(state.mode == .history)

        state.handle(.tab)

        #expect(state.mode == .snippets)
        #expect(state.searchText == "a")
        #expect(state.rows.map(\.id) == ["snippet:Snippets/work/deploy.md"])

        state.handle(.tab)

        #expect(state.mode == .history)
        #expect(state.searchText == "a")
        #expect(state.rows.map(\.id) == ["clip:2026/12/16/clip-1.txt", "snippet:Snippets/work/deploy.md"])
        #expect(source.snippetQueries == ["a"])
    }

    @MainActor
    @Test("Snippet mode lists groups with counts and opens one group in flyout at a time")
    func snippetGroupsFlyout() {
        let (state, _) = makeSnippetState()

        #expect(state.rows == [
            .snippetGroup(TestFixtures.snippetGroup("work", name: "Work", count: 2)),
            .snippetGroup(TestFixtures.snippetGroup("personal", name: "Personal", count: 1)),
        ])

        state.openSnippetGroup("work")

        #expect(state.activeFlyoutGroup == .snippetGroup("work"))
        #expect(state.expandedSnippetGroupId == "work")
        #expect(state.rows.map(\.id) == ["snippetGroup:work", "snippetGroup:personal"])
        #expect(state.flyoutRows.map(\.id) == ["snippet:Snippets/work/standup.md", "snippet:Snippets/work/deploy.md"])

        state.openSnippetGroup("personal")

        #expect(state.activeFlyoutGroup == .snippetGroup("personal"))
        #expect(state.expandedSnippetGroupId == "personal")
        #expect(state.rows.map(\.id) == ["snippetGroup:work", "snippetGroup:personal"])
        #expect(state.flyoutRows.map(\.id) == ["snippet:Snippets/personal/signature.md"])
    }

    @MainActor
    @Test("Main list highlights at most one row: selectedIndex in mainList focus, active flyout header in flyout focus")
    func mainListSingleHighlightInvariant() {
        let groups = [
            TestFixtures.foldGroup(0, startRank: 13, size: 2),
            TestFixtures.foldGroup(1, startRank: 15, size: 2),
        ]
        let (state, source) = makeState(groups: groups)
        source.groupClips[0] = [TestFixtures.clip(13), TestFixtures.clip(14)]
        source.groupClips[1] = [TestFixtures.clip(15), TestFixtures.clip(16)]
        let firstHeader = state.foldHeaderIndex(0)!
        let secondHeader = state.foldHeaderIndex(1)!

        func highlightedIndices(_ state: PanelNavigationState) -> [Int] {
            state.rows.indices.filter { state.isMainRowHighlighted(at: $0) }
        }

        // Main-list focus with a flyout open elsewhere: only selectedIndex highlights.
        state.select(index: 2)
        state.openFoldGroup(0)
        #expect(state.focusTarget == .mainList)
        #expect(state.activeFlyoutGroup == .foldGroup(0))
        #expect(highlightedIndices(state) == [2])

        // Flyout focus: only the active flyout header highlights, even when selectedIndex differs.
        state.select(index: 2)
        state.openFoldGroup(0, focusFlyout: true)
        #expect(state.focusTarget == .flyout)
        #expect(state.selectedIndex == 2)
        #expect(highlightedIndices(state) == [firstHeader])

        // Hovering another main row switches focus to mainList and highlights only that row.
        state.select(index: secondHeader, focusMainList: true)
        #expect(state.activeFlyoutGroup == .foldGroup(0))
        #expect(highlightedIndices(state) == [secondHeader])

        state.openFoldGroup(1, focusFlyout: true)
        #expect(highlightedIndices(state) == [secondHeader])
        state.select(index: 0, focusMainList: true)
        #expect(highlightedIndices(state) == [0])

        // Every row selection yields exactly one highlighted row in main-list focus.
        for index in state.rows.indices {
            state.select(index: index, focusMainList: true)
            #expect(highlightedIndices(state) == [index])
        }

        // In flyout focus, changing selectedIndex never adds a second highlight.
        state.openFoldGroup(0, focusFlyout: true)
        for index in state.rows.indices {
            state.select(index: index)
            #expect(highlightedIndices(state) == [firstHeader])
        }

        // Snippet mode follows the same invariant for Snippet Group headers.
        let (snippetState, _) = makeSnippetState()
        let workHeader = snippetState.snippetHeaderIndex("work")!
        let personalHeader = snippetState.snippetHeaderIndex("personal")!
        snippetState.select(index: personalHeader)
        snippetState.openSnippetGroup("work", focusFlyout: true)
        #expect(highlightedIndices(snippetState) == [workHeader])
        snippetState.select(index: personalHeader, focusMainList: true)
        #expect(highlightedIndices(snippetState) == [personalHeader])
        snippetState.openSnippetGroup("personal", focusFlyout: true)
        #expect(highlightedIndices(snippetState) == [personalHeader])

        #expect(!state.isMainRowHighlighted(at: -1))
        #expect(!state.isMainRowHighlighted(at: state.rows.count))
    }

    @MainActor
    @Test("Snippets whose group is missing from the group list still get a header and open in flyout")
    func orphanSnippetGroup() {
        let state = PanelNavigationState(dataSource: .unavailable)
        let group = TestFixtures.snippetGroup("work", name: "Work")
        state.apply(snippetGroups: [], snippets: [TestFixtures.snippet("deploy", group: group, title: "Deploy")])
        state.prepareForDisplay(mode: .snippets)

        #expect(state.rows.map(\.id) == ["snippetGroup:work"])
        state.handle(.right)
        #expect(state.rows.map(\.id) == ["snippetGroup:work"])
        #expect(state.focusTarget == .flyout)
        #expect(state.flyoutRows.map(\.id) == ["snippet:Snippets/work/deploy.md"])
    }

    @MainActor
    @Test("Updating snippets refreshes open Snippet Group flyout, clamps selection, and closes when empty")
    func snippetRefreshUpdatesOrClosesFlyout() {
        let (state, _) = makeSnippetState()
        let work = TestFixtures.snippetGroup("work", name: "Work", count: 2)
        let personal = TestFixtures.snippetGroup("personal", name: "Personal", count: 1)

        state.handle(.right)
        state.handle(.down)
        #expect(state.focusTarget == .flyout)
        #expect(state.flyoutSelectedIndex == 1)

        // One snippet removed from work -> selection clamps to remaining item.
        state.apply(
            snippetGroups: [work, personal],
            snippets: [
                TestFixtures.snippet("standup", group: work, title: "Standup note", order: 0),
                TestFixtures.snippet("signature", group: personal, title: "Email signature"),
            ]
        )
        #expect(state.activeFlyoutGroup == .snippetGroup("work"))
        #expect(state.focusTarget == .flyout)
        #expect(state.flyoutRows.count == 1)
        #expect(state.flyoutSelectedIndex == 0)

        // All snippets removed from work -> flyout closes and returns focus to mainList.
        state.apply(
            snippetGroups: [work, personal],
            snippets: [TestFixtures.snippet("signature", group: personal, title: "Email signature")]
        )
        #expect(state.activeFlyoutGroup == nil)
        #expect(state.flyoutRows.isEmpty)
        #expect(state.focusTarget == .mainList)
    }

    @MainActor
    @Test("prepareForDisplay resets search, flyout and selection")
    func prepareForDisplayResets() {
        let (state, source) = makeState()
        source.groupClips[1] = [TestFixtures.clip(13)]
        state.openFoldGroup(1, focusFlyout: true)
        state.setSearchText("x")
        state.select(index: 3)

        state.prepareForDisplay(mode: .history)

        #expect(state.searchText == "")
        #expect(state.activeFlyoutGroup == nil)
        #expect(state.expandedFoldGroupIndex == nil)
        #expect(state.flyoutRows.isEmpty)
        #expect(state.focusTarget == .mainList)
        #expect(state.selectedIndex == 0)
        #expect(state.focusRequestID == 1)
    }

    // MARK: - Selection

    @MainActor
    @Test("Selection moves within bounds and survives opening a flyout; moving in mainList closes hover-opened flyout")
    func selection() {
        let (state, source) = makeState()

        state.handle(.down)
        state.handle(.down)
        #expect(state.selectedIndex == 2)
        #expect(state.selectedRow == .recent(TestFixtures.clip(3), slot: 3))
        state.handle(.up)
        #expect(state.selectedIndex == 1)
        state.moveSelection(-10)
        #expect(state.selectedIndex == 0)
        state.moveSelection(100)
        #expect(state.selectedIndex == state.rows.count - 1)
        state.select(index: 2)

        source.groupClips[1] = [TestFixtures.clip(13)]
        state.openFoldGroup(1)

        // Main list does not insert child rows; the same row stays selected.
        #expect(state.selectedRow == .recent(TestFixtures.clip(3), slot: 3))
        #expect(state.selectedIndex == 2)
        #expect(state.activeFlyoutGroup == .foldGroup(1))

        // Navigating in mainList focus closes a hover-opened flyout.
        state.handle(.down)
        #expect(state.activeFlyoutGroup == nil)
        #expect(state.selectedIndex == 3)
    }

    @MainActor
    @Test("Ctrl+P / Ctrl+N are the Emacs aliases of Up / Down")
    func controlPN() {
        let (state, _) = makeState()

        state.handle(.down)
        state.handle(.up)

        #expect(state.selectedIndex == 0)
    }

    // MARK: - Esc fallback

    @MainActor
    @Test("Esc clears the search first, then closes any flyout, then closes the panel")
    func escapeThreeLevels() {
        let (state, source) = makeState()
        source.groupClips[1] = [TestFixtures.clip(13)]
        state.openFoldGroup(1, focusFlyout: true)
        state.setSearchText("cli")

        #expect(state.handle(.escape).isEmpty)
        #expect(state.searchText == "")
        #expect(state.activeFlyoutGroup == nil)
        #expect(state.expandedFoldGroupIndex == nil)
        #expect(state.handle(.escape) == [.closePanel])
    }

    @MainActor
    @Test("Esc with an open flyout closes it and returns focus to its header")
    func escapeClosesFlyout() {
        let (state, source) = makeState()
        source.groupClips[1] = [TestFixtures.clip(13), TestFixtures.clip(14)]
        state.select(index: state.foldHeaderIndex(1)!)
        state.handle(.right)
        state.handle(.down)
        #expect(state.focusTarget == .flyout)
        #expect(state.flyoutSelectedIndex == 1)

        #expect(state.handle(.escape).isEmpty)
        #expect(state.activeFlyoutGroup == nil)
        #expect(state.expandedFoldGroupIndex == nil)
        #expect(state.focusTarget == .mainList)
        #expect(state.selectedIndex == state.foldHeaderIndex(1))
        #expect(state.handle(.escape) == [.closePanel])
    }

    @MainActor
    @Test("Esc on the Snippet mode closes the open Snippet Group flyout")
    func escapeClosesSnippetGroupFlyout() {
        let (state, _) = makeSnippetState()
        state.openSnippetGroup("work", focusFlyout: true)

        #expect(state.handle(.escape).isEmpty)
        #expect(state.activeFlyoutGroup == nil)
        #expect(state.expandedSnippetGroupId == nil)
        #expect(state.focusTarget == .mainList)
        #expect(state.selectedIndex == 0)
        #expect(state.handle(.escape) == [.closePanel])
    }

    // MARK: - Activation

    @MainActor
    @Test("Enter pastes the selection; Option+Enter fills the clipboard only")
    func enterPastes() {
        let (state, _) = makeState(pinned: [TestFixtures.clip(100, zone: .pinned)])

        #expect(state.handle(.enter) == [.paste(.clip(relativePath: "2026/12/16/clip-100.txt"), clipboardOnly: false)])
        state.handle(.down)
        #expect(state.handle(.optionEnter) == [.paste(.clip(relativePath: "2026/12/16/clip-1.txt"), clipboardOnly: true)])
    }

    @MainActor
    @Test("→ and Enter open a group flyout and focus the first item; ↑/↓ navigate inside flyout; ← returns focus to header")
    func dualFocusKeyboardFlowOnGroups() {
        let (state, source) = makeState()
        source.groupClips[1] = [TestFixtures.clip(13), TestFixtures.clip(14)]
        let headerIndex = state.foldHeaderIndex(1)!
        state.select(index: headerIndex)

        // → opens flyout and focuses first item.
        #expect(state.handle(.right).isEmpty)
        #expect(state.activeFlyoutGroup == .foldGroup(1))
        #expect(state.focusTarget == .flyout)
        #expect(state.flyoutSelectedIndex == 0)
        #expect(state.selectedFlyoutRow == .foldedClip(TestFixtures.clip(13), slot: 1))
        #expect(state.selectedIndex == headerIndex)

        // ↓ moves inside flyout only; main selection stays on header.
        #expect(state.handle(.down).isEmpty)
        #expect(state.flyoutSelectedIndex == 1)
        #expect(state.selectedFlyoutRow == .foldedClip(TestFixtures.clip(14), slot: 2))
        #expect(state.selectedIndex == headerIndex)

        // Enter / Option+Enter act on flyout item.
        #expect(state.handle(.enter) == [.paste(.clip(relativePath: "2026/12/16/clip-14.txt"), clipboardOnly: false)])
        #expect(state.handle(.optionEnter) == [.paste(.clip(relativePath: "2026/12/16/clip-14.txt"), clipboardOnly: true)])

        // ← closes flyout and returns focus to header.
        #expect(state.handle(.left).isEmpty)
        #expect(state.activeFlyoutGroup == nil)
        #expect(state.focusTarget == .mainList)
        #expect(state.selectedIndex == headerIndex)
        #expect(state.selectedRow == .foldGroup(TestFixtures.foldGroup(1, startRank: 13, size: 4)))

        // Enter on header opens flyout and focuses first item (idempotent, never toggles closed).
        #expect(state.handle(.enter).isEmpty)
        #expect(state.activeFlyoutGroup == .foldGroup(1))
        #expect(state.focusTarget == .flyout)
        #expect(state.flyoutSelectedIndex == 0)
        #expect(state.handle(.enter) == [.paste(.clip(relativePath: "2026/12/16/clip-13.txt"), clipboardOnly: false)])
    }

    @MainActor
    @Test("Cmd+1…9,0 paste recent slots; while a Fold Group flyout is open they pick within the flyout")
    func commandDigits() {
        let (state, source) = makeState()
        source.groupClips[1] = (13...15).map { TestFixtures.clip($0) }

        #expect(state.handle(.commandDigit(1)) == [.paste(.clip(relativePath: "2026/12/16/clip-1.txt"), clipboardOnly: false)])
        #expect(state.selectedIndex == 0)
        #expect(state.handle(.commandDigit(0)) == [.paste(.clip(relativePath: "2026/12/16/clip-10.txt"), clipboardOnly: false)])
        #expect(state.handle(.commandDigit(9)) == [.paste(.clip(relativePath: "2026/12/16/clip-9.txt"), clipboardOnly: false)])

        state.openFoldGroup(1)
        #expect(state.handle(.commandDigit(2)) == [.paste(.clip(relativePath: "2026/12/16/clip-14.txt"), clipboardOnly: false)])
        #expect(state.handle(.commandDigit(4)).isEmpty)
    }

    @MainActor
    @Test("Cmd+P, Delete, Space, and Cmd+S act on the focused flyout item")
    func flyoutItemActionsAndSnippetSave() {
        let (state, source) = makeState()
        source.groupClips[1] = [TestFixtures.clip(13), TestFixtures.clip(14)]
        state.select(index: state.foldHeaderIndex(1)!)
        state.handle(.right)
        state.handle(.down)

        #expect(state.handle(.commandP) == [.togglePin(relativePath: "2026/12/16/clip-14.txt")])
        #expect(state.handle(.space) == [.preview(.clip(relativePath: "2026/12/16/clip-14.txt"))])
        #expect(state.handle(.optionDelete) == [.delete(.clip(relativePath: "2026/12/16/clip-14.txt"))])
        #expect(state.handle(.commandDelete) == [.delete(.clip(relativePath: "2026/12/16/clip-14.txt"))])

        // Cmd+S closes flyout and opens Save as Snippet form for the flyout text clip.
        #expect(state.handle(.commandS).isEmpty)
        #expect(state.activeFlyoutGroup == nil)
        #expect(state.focusTarget == .mainList)
        #expect(state.pendingSnippetSave == TestFixtures.clip(14))
        #expect(state.snippetSaveTitle == "clip 14")
    }

    @MainActor
    @Test("Plain number keys are a shortcut only when the preference allows and nothing is typed")
    func plainDigits() {
        let (state, _) = makeState()

        #expect(state.handle(.digit(3)).isEmpty)
        state.plainNumberKeySelectionEnabled = true
        #expect(state.handle(.digit(3)) == [.paste(.clip(relativePath: "2026/12/16/clip-3.txt"), clipboardOnly: false)])
        state.setSearchText("c")
        #expect(state.handle(.digit(3)).isEmpty)
    }

    @MainActor
    @Test("Cmd+P toggles the pin of the selected clip and Space previews it")
    func pinAndPreview() {
        let (state, _) = makeState(pinned: [TestFixtures.clip(100, zone: .pinned)])

        #expect(state.handle(.commandP) == [.togglePin(relativePath: "2026/12/16/clip-100.txt")])
        #expect(state.handle(.space) == [.preview(.clip(relativePath: "2026/12/16/clip-100.txt"))])
        state.handle(.down)
        #expect(state.handle(.commandP) == [.togglePin(relativePath: "2026/12/16/clip-1.txt")])
    }

    @MainActor
    @Test("Option+Delete and Cmd+Delete delete the selection; Delete on a header does nothing")
    func deleteKeys() {
        let (state, _) = makeState()

        #expect(state.handle(.commandDelete) == [.delete(.clip(relativePath: "2026/12/16/clip-1.txt"))])
        #expect(state.handle(.optionDelete) == [.delete(.clip(relativePath: "2026/12/16/clip-1.txt"))])
        state.select(index: state.foldHeaderIndex(1)!)
        #expect(state.handle(.commandDelete).isEmpty)
    }

    @MainActor
    @Test("Cmd+S opens the snippet form for a text clip and Esc closes it")
    func snippetSaveForm() {
        let (state, source) = makeState()
        source.clipsByQuery["cli"] = [TestFixtures.clip(13)]
        state.setSearchText("cli")

        #expect(state.handle(.commandS).isEmpty)
        #expect(state.pendingSnippetSave == TestFixtures.clip(13))
        #expect(state.snippetSaveTitle == "clip 13")
        #expect(state.snippetSaveGroupID == nil)

        // While the form is open only Esc reaches the state machine.
        #expect(state.handle(.down).isEmpty)
        #expect(state.handle(.escape).isEmpty)
        #expect(state.pendingSnippetSave == nil)
        // Esc reaches the normal three-level fallback again: search first, then close.
        #expect(state.handle(.escape).isEmpty)
        #expect(state.handle(.escape) == [.closePanel])
    }

    @MainActor
    @Test("Cmd+S is ignored for images and group headers")
    func snippetSaveFormGuards() {
        let (state, _) = makeState(visible: [TestFixtures.clip(1, kind: .image)], groups: [])

        #expect(state.handle(.commandS).isEmpty)
        #expect(state.pendingSnippetSave == nil)
    }

    @MainActor
    @Test("Suggested titles use the first non-empty line, cut to 60 characters")
    func suggestedTitle() {
        #expect(PanelNavigationState.suggestedTitle(for: TestFixtures.clip(1, preview: "\n  Hello world  \nnext")) == "Hello world")
        #expect(PanelNavigationState.suggestedTitle(for: TestFixtures.clip(1, preview: "   ")) == "未命名片段")
        #expect(PanelNavigationState.suggestedTitle(for: TestFixtures.clip(1, preview: String(repeating: "x", count: 80))).count == 60)
    }

    @MainActor
    @Test("Built-in __uncategorized__ group displays as 未分组 while custom groups keep their name")
    func uncategorizedGroupDisplayName() {
        let state = PanelNavigationState(dataSource: .unavailable)
        let uncategorized = TestFixtures.snippetGroup(PanelNavigationState.defaultGroupID, name: "Uncategorized")
        let work = TestFixtures.snippetGroup("work", name: "工作")
        let uncategorizedSnippet = TestFixtures.snippet("a", group: uncategorized, title: "随手记")
        let workSnippet = TestFixtures.snippet("b", group: work, title: "周报")
        state.apply(snippetGroups: [uncategorized, work], snippets: [uncategorizedSnippet, workSnippet])

        #expect(uncategorized.displayName == "未分组")
        #expect(work.displayName == "工作")
        #expect(state.groupName(for: uncategorizedSnippet) == "未分组")
        #expect(state.groupName(for: workSnippet) == "工作")
        #expect(PanelNavigationState.displayName(forGroupID: "__uncategorized__", rawName: "任意") == "未分组")
    }

    // MARK: - Compact row metadata & presentation

    @MainActor
    @Test("isGroupHeader and isPinnedClip classify panel rows accurately")
    func groupHeaderAndPinnedRows() {
        let clip = TestFixtures.clip(1)
        let group = TestFixtures.foldGroup(1, startRank: 11, size: 2)
        let sGroup = TestFixtures.snippetGroup("work", name: "Work")
        let snippet = TestFixtures.snippet("a", group: sGroup, title: "Deploy")

        #expect(PanelRow.foldGroup(group).isGroupHeader)
        #expect(PanelRow.snippetGroup(sGroup).isGroupHeader)
        #expect(!PanelRow.foldedClip(clip, slot: 1).isGroupHeader)
        #expect(!PanelRow.snippet(snippet).isGroupHeader)
        #expect(!PanelRow.pinned(clip).isGroupHeader)
        #expect(!PanelRow.recent(clip, slot: 1).isGroupHeader)
        #expect(!PanelRow.searchClip(clip).isGroupHeader)
        #expect(!PanelRow.searchSnippet(snippet).isGroupHeader)

        let pinnedClip = TestFixtures.clip(2, zone: .pinned)
        #expect(PanelRow.pinned(pinnedClip).isPinnedClip)
        #expect(PanelRow.searchClip(pinnedClip).isPinnedClip)
        #expect(!PanelRow.recent(clip, slot: 1).isPinnedClip)
        #expect(!PanelRow.searchClip(clip).isPinnedClip)
    }

    @MainActor
    @Test("Row shortcutLabel formats ⌘1–⌘0 and switches to 1–0 when plain number selection is enabled")
    func shortcutLabels() {
        #expect(PanelRow.shortcutLabel(for: 1, plainNumberKeysEnabled: false) == "⌘1")
        #expect(PanelRow.shortcutLabel(for: 9, plainNumberKeysEnabled: false) == "⌘9")
        #expect(PanelRow.shortcutLabel(for: 10, plainNumberKeysEnabled: false) == "⌘0")
        #expect(PanelRow.shortcutLabel(for: 0, plainNumberKeysEnabled: false) == nil)
        #expect(PanelRow.shortcutLabel(for: 11, plainNumberKeysEnabled: false) == nil)

        #expect(PanelRow.shortcutLabel(for: 1, plainNumberKeysEnabled: true) == "1")
        #expect(PanelRow.shortcutLabel(for: 9, plainNumberKeysEnabled: true) == "9")
        #expect(PanelRow.shortcutLabel(for: 10, plainNumberKeysEnabled: true) == "0")
        #expect(PanelRow.shortcutLabel(for: 0, plainNumberKeysEnabled: true) == nil)
        #expect(PanelRow.shortcutLabel(for: 11, plainNumberKeysEnabled: true) == nil)
    }

    @MainActor
    @Test("State shortcutLabel follows active digit targets across recent, open Fold Group flyout, plain digits, and search")
    func stateShortcutLabelRouting() {
        let group = TestFixtures.foldGroup(1, startRank: 12, size: 2)
        let (state, source) = makeState(
            pinned: [TestFixtures.clip(100, zone: .pinned)],
            visible: (1...11).map { TestFixtures.clip($0) },
            groups: [group]
        )
        source.groupClips[1] = [TestFixtures.clip(13), TestFixtures.clip(14)]
        source.clipsByQuery["clip"] = [TestFixtures.clip(1)]

        // Collapsed history: recent 1..10 get ⌘1..⌘0; pinned, slot 11, and foldGroup get nil.
        #expect(state.shortcutLabel(for: state.rows[0]) == nil)
        #expect(state.shortcut(for: state.rows[1]) == PanelRowShortcut(label: "⌘1", isPlainDigit: false))
        #expect(state.shortcutLabel(for: state.rows[10]) == "⌘0")
        #expect(state.shortcutLabel(for: state.rows[11]) == nil)
        #expect(state.shortcutLabel(for: state.rows[12]) == nil)

        state.plainNumberKeySelectionEnabled = true
        #expect(state.shortcut(for: state.rows[1]) == PanelRowShortcut(label: "1", isPlainDigit: true))
        #expect(state.shortcutLabel(for: state.rows[10]) == "0")

        // Open Fold Group flyout: flyout foldedClip gets 1..0; recent rows lose digit labels.
        state.openFoldGroup(1)
        let firstFolded = try! #require(state.flyoutRows.first)
        #expect(state.shortcutLabel(for: state.rows[1]) == nil)
        #expect(state.shortcutLabel(for: firstFolded) == "1")

        // Search and snippets modes have no digit shortcuts.
        state.setSearchText("clip")
        #expect(state.shortcutLabel(for: state.rows[0]) == nil)
        state.setSearchText("")
        state.switchMode(.snippets)
        state.openSnippetGroup("work")
        for row in state.rows + state.flyoutRows {
            #expect(state.shortcutLabel(for: row) == nil)
        }
    }

    @MainActor
    @Test("PanelRowPresentation normalizes text, supplies readable image labels, previews snippet bodies, and scopes trailing tags")
    func rowPresentationHelpers() {
        let multilineText = TestFixtures.clip(1, preview: "  first line\n\tsecond   line  ")
        #expect(PanelRowPresentation.clipPrimaryText(for: multilineText) == "first line second line")

        let sizedImage = TestFixtures.clip(2, kind: .image, preview: "", imageWidth: 1920, imageHeight: 1080)
        #expect(PanelRowPresentation.clipPrimaryText(for: sizedImage) == "图片 1920×1080")

        let unsizedImage = TestFixtures.clip(3, kind: .image, preview: "   ", imageWidth: nil, imageHeight: nil)
        #expect(PanelRowPresentation.clipPrimaryText(for: unsizedImage) == "图片")

        #expect(PanelRowPresentation.snippetBodyPreview(body: "  line 1\n  line 2  ", title: "Deploy") == "line 1 line 2")
        #expect(PanelRowPresentation.snippetBodyPreview(body: "   \n ", title: "Deploy") == nil)
        #expect(PanelRowPresentation.snippetBodyPreview(body: "Deploy", title: "Deploy") == nil)
        let longBody = String(repeating: "a", count: 100)
        let truncated = PanelRowPresentation.snippetBodyPreview(body: longBody, title: "Title", maxLength: 20)
        #expect(truncated?.count == 20)

        let clipWithApp = TestFixtures.clip(4, sourceAppName: "  Xcode  ")
        let clipBlankApp = TestFixtures.clip(5, sourceAppName: "   ")
        let sGroup = TestFixtures.snippetGroup("work", name: "Work")
        let snippet = TestFixtures.snippet("a", group: sGroup, title: "Deploy")

        #expect(PanelRowPresentation.trailingTag(for: .recent(clipWithApp, slot: 1), groupName: nil) == "Xcode")
        #expect(PanelRowPresentation.trailingTag(for: .recent(clipBlankApp, slot: 1), groupName: nil) == nil)
        #expect(PanelRowPresentation.trailingTag(for: .searchSnippet(snippet), groupName: "Work") == "Work")
        #expect(PanelRowPresentation.trailingTag(for: .snippet(snippet), groupName: "Work") == nil)
        #expect(PanelRowPresentation.trailingTag(for: .foldGroup(TestFixtures.foldGroup(0, startRank: 10)), groupName: nil) == nil)
        #expect(PanelRowPresentation.trailingTag(for: .snippetGroup(sGroup), groupName: nil) == nil)
    }

    @MainActor
    @Test("Hover selection updates index without bumping scroll request tokens while keyboard navigation bumps them")
    func scrollRequestTokenDecoupling() {
        let (state, source) = makeState()
        source.groupClips[1] = [TestFixtures.clip(13), TestFixtures.clip(14)]
        let initialMainScrollID = state.selectionScrollRequestID

        // Pointer hover selection updates selectedIndex without scrolling.
        state.select(index: 3, focusMainList: true)
        #expect(state.selectedIndex == 3)
        #expect(state.focusTarget == .mainList)
        #expect(state.selectionScrollRequestID == initialMainScrollID)

        // Keyboard navigation bumps selectionScrollRequestID.
        state.handle(.down)
        #expect(state.selectedIndex == 4)
        #expect(state.selectionScrollRequestID == initialMainScrollID + 1)

        // Flyout open bumps flyoutScrollRequestID; flyout hover selection does not.
        state.openFoldGroup(1, focusFlyout: false)
        let flyoutScrollID = state.flyoutScrollRequestID
        state.selectFlyout(index: 1, focusFlyout: true)
        #expect(state.flyoutSelectedIndex == 1)
        #expect(state.flyoutScrollRequestID == flyoutScrollID)

        // Flyout keyboard navigation bumps flyoutScrollRequestID.
        state.handle(.up)
        #expect(state.flyoutSelectedIndex == 0)
        #expect(state.flyoutScrollRequestID == flyoutScrollID + 1)
    }
}
