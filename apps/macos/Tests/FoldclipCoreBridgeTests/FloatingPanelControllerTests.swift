import AppKit
import Foundation
import Testing
@testable import FoldclipCoreBridge

@MainActor
private final class RecordingAutoPaste: AutoPasteControlling {
    var autoPasteRequests: [AutoPasteRequest] = []
    var clipboardOnlyRequests: [AutoPasteRequest] = []

    func autoPaste(_ request: AutoPasteRequest) -> AutoPasteOutcome {
        autoPasteRequests.append(request)
        return AutoPasteOutcome(delivery: .clipboardAndPaste, notice: nil, promotedRelativePath: nil, changeCount: autoPasteRequests.count)
    }

    func fillClipboardOnly(_ request: AutoPasteRequest) -> AutoPasteOutcome {
        clipboardOnlyRequests.append(request)
        return AutoPasteOutcome(delivery: .clipboardOnly, notice: nil, promotedRelativePath: nil, changeCount: clipboardOnlyRequests.count)
    }
}

@MainActor
private final class VirtualClock {
    var now: TimeInterval
    var doubleClickInterval: TimeInterval

    init(now: TimeInterval = 100.0, doubleClickInterval: TimeInterval = 0.35) {
        self.now = now
        self.doubleClickInterval = doubleClickInterval
    }
}

@MainActor
@Suite("FloatingPanelController")
struct FloatingPanelControllerTests {
    @MainActor
    private struct Harness {
        let root: URL
        let store: FoldclipStore
        let suiteName: String
        let autoPaste: RecordingAutoPaste
        let state: PanelNavigationState
        let controller: FloatingPanelController
        let clock: VirtualClock

        func cleanUp() {
            store.shutdown()
            UserDefaults(suiteName: suiteName)?.removePersistentDomain(forName: suiteName)
            try? FileManager.default.removeItem(at: root)
        }
    }

    private func makeHarness(
        texts: [String] = ["first clip", "second clip"],
        pinnedTexts: [String] = [],
        snippetGroupNames: [String] = [],
        visibleHistory: UInt32 = 10,
        foldGroupSize: UInt32 = 10,
        startTime: TimeInterval = 100.0
    ) throws -> (harness: Harness, groups: [SnippetGroup]) {
        let root = try TestFixtures.makeTemporaryDirectory()
        let syncFolder = root.appendingPathComponent("sync", isDirectory: true)
        let cache = root.appendingPathComponent("cache", isDirectory: true)
        let suite = TestFixtures.makeUserDefaults()
        let preferences = LocalPreferencesStore(defaults: suite.defaults)
        preferences.setCustomSyncFolderPath(syncFolder.path)

        let store = try FoldclipStore(preferencesStore: preferences, cacheDirectory: cache)

        var config = try store.config().config
        config.display.defaultVisibleHistory = visibleHistory
        config.display.foldGroupSize = foldGroupSize
        try store.updateConfig(config)

        for text in texts {
            _ = try store.writeText(text, sidecar: .disabled)
        }
        for pinnedText in pinnedTexts {
            if case let .written(summary) = try store.writeText(pinnedText, sidecar: .disabled) {
                _ = try store.pin(relativePath: summary.relativePath)
            }
        }

        var createdGroups: [SnippetGroup] = []
        for (idx, name) in snippetGroupNames.enumerated() {
            let group = try store.createSnippetGroup(CreateSnippetGroupRequest(name: name, order: Int32(idx), enabled: true))
            createdGroups.append(group)
            _ = try store.createSnippet(CreateSnippetRequest(groupId: group.id, title: "\(name)-1", body: "\(name) body 1", order: 0, enabled: true))
            _ = try store.createSnippet(CreateSnippetRequest(groupId: group.id, title: "\(name)-2", body: "\(name) body 2", order: 1, enabled: true))
        }

        store.refresh()

        let autoPaste = RecordingAutoPaste()
        let state = PanelNavigationState(dataSource: PanelNavigationState.DataSource(
            searchClips: { try store.search($0) },
            searchSnippets: { try store.searchSnippets($0) },
            foldGroupClips: { try store.foldGroupClips(groupIndex: $0) }
        ))
        let clock = VirtualClock(now: startTime, doubleClickInterval: 0.35)
        var dependencies = FloatingPanelController.Dependencies(
            store: store,
            preferences: preferences,
            autoPaste: autoPaste,
            frontmostApplication: StubApplicationProvider(),
            focusRestorer: FakeFocusRestorer()
        )
        dependencies.now = { clock.now }
        dependencies.doubleClickInterval = { clock.doubleClickInterval }

        let controller = FloatingPanelController(state: state, dependencies: dependencies)
        controller.syncStore()
        state.prepareForDisplay(mode: .history)

        return (
            Harness(
                root: root,
                store: store,
                suiteName: suite.suiteName,
                autoPaste: autoPaste,
                state: state,
                controller: controller,
                clock: clock
            ),
            createdGroups
        )
    }

    @Test("Single click selects pinned, recent, folded, and snippet rows immediately without pasting")
    func singleClickSelectsImmediatelyWithoutPasting() throws {
        let (harness, groups) = try makeHarness(
            texts: ["older-1", "older-2", "recent-1"],
            pinnedTexts: ["pinned-1"],
            snippetGroupNames: ["Work"],
            visibleHistory: 1,
            foldGroupSize: 2,
            startTime: 100.0
        )
        defer { harness.cleanUp() }

        let state = harness.state
        let controller = harness.controller

        // Expected rows: [0: pinned, 1: recent, 2: foldGroup]
        #expect(state.rows.count == 3)
        #expect(state.selectedIndex == 0)

        // Single-click recent row (index 1)
        controller.click(index: 1)
        #expect(state.selectedIndex == 1)
        #expect(harness.autoPaste.autoPasteRequests.isEmpty)

        // Single-click pinned row (index 0)
        harness.clock.now += 0.50
        controller.click(index: 0)
        #expect(state.selectedIndex == 0)
        #expect(harness.autoPaste.autoPasteRequests.isEmpty)

        // Single-click fold group header (index 2) expands it; single-click folded clip (index 3) selects it
        harness.clock.now += 0.50
        controller.click(index: 2)
        #expect(state.expandedFoldGroupIndex != nil)
        #expect(state.selectedIndex == 2)
        #expect(harness.autoPaste.autoPasteRequests.isEmpty)

        harness.clock.now += 0.50
        controller.click(index: 3)
        #expect(state.selectedIndex == 3)
        if case .foldedClip = state.rows[3] {
            // Expected folded clip row
        } else {
            Issue.record("Expected foldedClip at index 3")
        }
        #expect(harness.autoPaste.autoPasteRequests.isEmpty)

        // Switch to snippets mode, expand group, single-click snippet row
        state.switchMode(.snippets)
        harness.clock.now += 0.50
        controller.click(index: 0)
        #expect(state.expandedSnippetGroupId == groups[0].id)
        #expect(state.selectedIndex == 0)

        harness.clock.now += 0.50
        controller.click(index: 1)
        #expect(state.selectedIndex == 1)
        #expect(harness.autoPaste.autoPasteRequests.isEmpty)
    }

    @Test("Second click on same row within double-click interval pastes and resets click record")
    func doubleClickWithinIntervalPastesAndResets() throws {
        let (harness, _) = try makeHarness(texts: ["first clip", "second clip"], startTime: 200.0)
        defer { harness.cleanUp() }

        let state = harness.state
        let controller = harness.controller

        // First click selects row 1 immediately without pasting.
        controller.click(index: 1)
        #expect(state.selectedIndex == 1)
        #expect(harness.autoPaste.autoPasteRequests.isEmpty)

        // Second click within interval pastes.
        let expectedText = try harness.store.clipText(relativePath: try #require(state.rows[1].clip?.relativePath))
        harness.clock.now += 0.20
        controller.click(index: 1)
        #expect(harness.autoPaste.autoPasteRequests.count == 1)
        #expect(harness.autoPaste.autoPasteRequests.first?.text == expectedText)

        // Immediate third click does NOT double-paste because the click record was reset.
        harness.clock.now += 0.05
        controller.click(index: 1)
        #expect(harness.autoPaste.autoPasteRequests.count == 1)
    }

    @Test("Clicking same row after double-click interval does not paste until another quick click")
    func clickAfterIntervalDoesNotPaste() throws {
        let (harness, _) = try makeHarness(texts: ["alpha", "beta"], startTime: 300.0)
        defer { harness.cleanUp() }

        let controller = harness.controller

        // Click row 0 (already selected on open): selects without pasting.
        controller.click(index: 0)
        #expect(harness.state.selectedIndex == 0)
        #expect(harness.autoPaste.autoPasteRequests.isEmpty)

        // Click again after interval (> 0.35s): refreshes timestamp, still no paste.
        harness.clock.now += 0.40
        controller.click(index: 0)
        #expect(harness.autoPaste.autoPasteRequests.isEmpty)

        // Third click within interval from the second click: pastes.
        harness.clock.now += 0.10
        controller.click(index: 0)
        #expect(harness.autoPaste.autoPasteRequests.count == 1)
    }

    @Test("Quickly clicking different rows selects the second row without pasting")
    func quickClicksOnDifferentRowsDoNotPaste() throws {
        let (harness, _) = try makeHarness(texts: ["row-a", "row-b"], startTime: 400.0)
        defer { harness.cleanUp() }

        let controller = harness.controller
        controller.click(index: 0)
        harness.clock.now += 0.10
        controller.click(index: 1)

        #expect(harness.state.selectedIndex == 1)
        #expect(harness.autoPaste.autoPasteRequests.isEmpty)
    }

    @Test("Moving selection via keyboard before clicking the previous row within interval does not paste")
    func keyboardNavigationInvalidatesDoubleClickOnPreviousRow() throws {
        let (harness, _) = try makeHarness(texts: ["row-0", "row-1"], startTime: 500.0)
        defer { harness.cleanUp() }

        let controller = harness.controller
        controller.click(index: 0)
        #expect(harness.state.selectedIndex == 0)

        harness.state.handle(.down)
        #expect(harness.state.selectedIndex == 1)

        harness.clock.now += 0.10
        controller.click(index: 0)
        #expect(harness.state.selectedIndex == 0)
        #expect(harness.autoPaste.autoPasteRequests.isEmpty)
    }

    @Test("Group headers toggle immediately, keep selection on header when an upper group collapses, and never paste on rapid clicks")
    func groupHeaderClickTogglesAndKeepsHeaderSelected() throws {
        let (harness, groups) = try makeHarness(
            texts: (1...5).map { "clip-\($0)" },
            snippetGroupNames: ["Work", "Personal"],
            visibleHistory: 1,
            foldGroupSize: 2,
            startTime: 600.0
        )
        defer { harness.cleanUp() }

        let state = harness.state
        let controller = harness.controller

        // Expand first Fold Group (index 1).
        controller.click(index: 1)
        guard case .foldGroup(let firstFold) = state.rows[1] else {
            Issue.record("Expected first foldGroup at index 1")
            return
        }
        #expect(state.expandedFoldGroupIndex == firstFold.index)
        #expect(state.selectedIndex == 1)

        // Rapid second click on the same Fold Group header collapses it and never pastes.
        harness.clock.now += 0.10
        controller.click(index: 1)
        #expect(state.expandedFoldGroupIndex == nil)
        #expect(state.selectedIndex == 1)
        #expect(harness.autoPaste.autoPasteRequests.isEmpty)

        // Expand first Fold Group again, then click second Fold Group header below it.
        harness.clock.now += 0.50
        controller.click(index: 1)
        let secondFoldHeaderBefore = try #require(state.rows.firstIndex {
            if case .foldGroup(let group) = $0 { return group.index != firstFold.index }
            return false
        })
        harness.clock.now += 0.10
        controller.click(index: secondFoldHeaderBefore)
        #expect(state.expandedFoldGroupIndex != firstFold.index)
        #expect(state.expandedFoldGroupIndex != nil)
        #expect(state.selectedRow?.isGroupHeader == true)
        if case .foldGroup(let expanded) = state.selectedRow {
            #expect(expanded.index == state.expandedFoldGroupIndex)
        } else {
            Issue.record("Expected selectedRow to remain on the clicked foldGroup header")
        }
        #expect(harness.autoPaste.autoPasteRequests.isEmpty)

        // Same check in Snippets mode: expand Work, then click Personal below it.
        state.switchMode(.snippets)
        harness.clock.now += 0.50
        controller.click(index: 0)
        #expect(state.expandedSnippetGroupId == groups[0].id)
        #expect(state.selectedIndex == 0)

        let personalIndexBefore = try #require(state.snippetHeaderIndex(groups[1].id))
        harness.clock.now += 0.10
        controller.click(index: personalIndexBefore)
        #expect(state.expandedSnippetGroupId == groups[1].id)
        #expect(state.selectedIndex == state.snippetHeaderIndex(groups[1].id))
        #expect(harness.autoPaste.autoPasteRequests.isEmpty)
    }

    @Test("FloatingPanelView rowView never attaches a competing double-tap gesture")
    func floatingPanelViewHasNoDoubleTapGestureOnRowView() throws {
        let testsDirectory = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
        let floatingPanelView = testsDirectory
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .appendingPathComponent("Sources/FoldclipCoreBridge/FloatingPanelView.swift")
        let source = try String(contentsOf: floatingPanelView, encoding: .utf8)
        let lines = source.components(separatedBy: "\n")
        let startIndex = try #require(lines.firstIndex { $0.contains("private func rowView(") })

        var braceDepth = 0
        var opened = false
        var rowViewLines: [String] = []
        for line in lines[startIndex...] {
            rowViewLines.append(line)
            for char in line {
                if char == "{" {
                    braceDepth += 1
                    opened = true
                } else if char == "}" {
                    braceDepth -= 1
                }
            }
            if opened && braceDepth == 0 {
                break
            }
        }
        #expect(opened && braceDepth == 0)

        for line in rowViewLines {
            let trimmed = line.trimmingCharacters(in: .whitespaces)
            guard !trimmed.hasPrefix("//") else { continue }
            #expect(!trimmed.contains("onTapGesture(count: 2)"))
        }
    }

    @Test("FloatingPanel and side preview use slender compact 420x480 / 340x480 dimensions with aligned height")
    func compactPanelAndPreviewDimensions() {
        #expect(FloatingPanelController.panelSize == NSSize(width: 420, height: 480))
        #expect(PreviewPopoverController.size == NSSize(width: 340, height: 480))
        #expect(PreviewPopoverController.size.height == FloatingPanelController.panelSize.height)

        let screen = PanelScreen(
            frame: CGRect(x: 0, y: 0, width: 1440, height: 900),
            visibleFrame: CGRect(x: 0, y: 25, width: 1440, height: 875)
        )
        let anchor = CGRect(x: 200, y: 300, width: 420, height: 480)
        let previewFrame = PreviewPopoverController.frame(beside: anchor, screens: [screen])
        #expect(previewFrame.size == PreviewPopoverController.size)
        #expect(previewFrame.maxY == anchor.maxY)
        #expect(previewFrame.minY == anchor.minY)
    }

    @Test("FloatingPanelView footer exposes the 4 core shortcut hints")
    func footerCoreHints() {
        #expect(FloatingPanelView.coreHints.count == 4)
        #expect(FloatingPanelView.coreHints.map(\.key) == ["↵", "⌘P", "Space", "Tab"])
        #expect(FloatingPanelView.coreHints.map(\.label) == ["粘贴", "置顶", "预览", "切换"])
    }
}
