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

private final class StubScreensProvider: PanelScreenProviding {
    var panelScreens: [PanelScreen]

    init(_ screens: [PanelScreen]) {
        self.panelScreens = screens
    }
}

private final class StubMouseLocationProvider: MouseLocationProviding {
    var mouseLocation: CGPoint

    init(_ point: CGPoint) {
        self.mouseLocation = point
    }
}

private final class StubTextCursorLocator: TextCursorLocating {
    var rect: CGRect?

    init(_ rect: CGRect? = nil) {
        self.rect = rect
    }

    func textCursorRect() -> CGRect? {
        rect
    }
}

@MainActor
@Suite("FloatingPanelController")
struct FloatingPanelControllerTests {
    @MainActor
    private struct Harness {
        let root: URL
        let store: FoldclipStore
        let preferences: LocalPreferencesStore
        let suiteName: String
        let autoPaste: RecordingAutoPaste
        let screens: StubScreensProvider
        let mouse: StubMouseLocationProvider
        let cursor: StubTextCursorLocator
        let state: PanelNavigationState
        let controller: FloatingPanelController
        let clock: VirtualClock

        func cleanUp() {
            controller.hide(restoreFocus: false)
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
        startTime: TimeInterval = 100.0,
        screens: [PanelScreen] = [
            PanelScreen(
                frame: CGRect(x: 0, y: 0, width: 1440, height: 900),
                visibleFrame: CGRect(x: 0, y: 25, width: 1440, height: 875)
            ),
        ],
        mouseLocation: CGPoint = CGPoint(x: 720, y: 500),
        textCursorRect: CGRect? = nil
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
        let screensProvider = StubScreensProvider(screens)
        let mouseProvider = StubMouseLocationProvider(mouseLocation)
        let cursorLocator = StubTextCursorLocator(textCursorRect)
        var dependencies = FloatingPanelController.Dependencies(
            store: store,
            preferences: preferences,
            autoPaste: autoPaste,
            frontmostApplication: StubApplicationProvider(),
            focusRestorer: FakeFocusRestorer()
        )
        dependencies.screens = screensProvider
        dependencies.mouseLocation = mouseProvider
        dependencies.textCursor = cursorLocator
        dependencies.now = { clock.now }
        dependencies.doubleClickInterval = { clock.doubleClickInterval }

        let controller = FloatingPanelController(state: state, dependencies: dependencies)
        controller.syncStore()
        state.prepareForDisplay(mode: .history)

        return (
            Harness(
                root: root,
                store: store,
                preferences: preferences,
                suiteName: suite.suiteName,
                autoPaste: autoPaste,
                screens: screensProvider,
                mouse: mouseProvider,
                cursor: cursorLocator,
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

    @Test("FloatingPanel drag guard blocks search inputs, scrollers and controls while allowing background areas and threshold checks")
    func dragHitTestGuardAndThreshold() {
        #expect(!FloatingPanel.viewBlocksWindowDrag(nil))
        #expect(!FloatingPanel.viewBlocksWindowDrag(NSView(frame: .zero)))
        #expect(!FloatingPanel.viewBlocksWindowDrag(NSTextField(labelWithString: "静态标签")))

        let editableField = NSTextField(string: "search")
        #expect(FloatingPanel.viewBlocksWindowDrag(editableField))

        let selectableField = NSTextField(labelWithString: "selectable")
        selectableField.isSelectable = true
        #expect(FloatingPanel.viewBlocksWindowDrag(selectableField))

        let textView = NSTextView(frame: NSRect(x: 0, y: 0, width: 100, height: 24))
        let textChild = NSView(frame: .zero)
        textView.addSubview(textChild)
        #expect(FloatingPanel.viewBlocksWindowDrag(textView))
        #expect(FloatingPanel.viewBlocksWindowDrag(textChild))

        let scroller = NSScroller(frame: NSRect(x: 0, y: 0, width: 12, height: 100))
        #expect(FloatingPanel.viewBlocksWindowDrag(scroller))

        let button = NSButton(title: "Clear", target: nil, action: nil)
        let buttonChild = NSView(frame: .zero)
        button.addSubview(buttonChild)
        #expect(FloatingPanel.viewBlocksWindowDrag(button))
        #expect(FloatingPanel.viewBlocksWindowDrag(buttonChild))

        #expect(!FloatingPanel.shouldStartWindowDrag(from: CGPoint(x: 10, y: 10), to: CGPoint(x: 11, y: 11)))
        #expect(FloatingPanel.shouldStartWindowDrag(from: CGPoint(x: 10, y: 10), to: CGPoint(x: 13, y: 10)))
        #expect(FloatingPanel.shouldStartWindowDrag(from: CGPoint(x: 10, y: 10), to: CGPoint(x: 12.2, y: 12.2)))

        let interactiveRects = [CGRect(x: 6, y: 6, width: 280, height: 26), CGRect(x: 300, y: 6, width: 114, height: 26)]
        #expect(FloatingPanel.blocksWindowDrag(
            hitView: NSView(frame: .zero),
            contentPoint: CGPoint(x: 14, y: 19),
            interactiveRects: interactiveRects
        ))
        #expect(FloatingPanel.blocksWindowDrag(
            hitView: NSView(frame: .zero),
            contentPoint: CGPoint(x: 350, y: 19),
            interactiveRects: interactiveRects
        ))
        #expect(!FloatingPanel.blocksWindowDrag(
            hitView: NSView(frame: .zero),
            contentPoint: CGPoint(x: 200, y: 120),
            interactiveRects: interactiveRects
        ))
    }

    @Test("Sub-threshold mouse sequence does not start window drag and hide cancels pending drag replay")
    func subThresholdSendEventAndHideCancelsPendingDrag() throws {
        let panel = FloatingPanel(contentRect: NSRect(x: 100, y: 100, width: 420, height: 480))
        let content = NSView(frame: NSRect(x: 0, y: 0, width: 420, height: 480))
        panel.contentView = content

        var dragCallbackCount = 0
        panel.onUserDidDrag = { _ in dragCallbackCount += 1 }

        let down = try #require(NSEvent.mouseEvent(
            with: .leftMouseDown,
            location: NSPoint(x: 200, y: 200),
            modifierFlags: [],
            timestamp: 1,
            windowNumber: panel.windowNumber,
            context: nil,
            eventNumber: 1,
            clickCount: 1,
            pressure: 1
        ))
        let smallDrag = try #require(NSEvent.mouseEvent(
            with: .leftMouseDragged,
            location: NSPoint(x: 201, y: 201),
            modifierFlags: [],
            timestamp: 1.01,
            windowNumber: panel.windowNumber,
            context: nil,
            eventNumber: 2,
            clickCount: 1,
            pressure: 1
        ))
        let up = try #require(NSEvent.mouseEvent(
            with: .leftMouseUp,
            location: NSPoint(x: 201, y: 201),
            modifierFlags: [],
            timestamp: 1.02,
            windowNumber: panel.windowNumber,
            context: nil,
            eventNumber: 3,
            clickCount: 1,
            pressure: 0
        ))

        panel.sendEvent(down)
        panel.sendEvent(smallDrag)
        panel.sendEvent(up)
        #expect(dragCallbackCount == 0)
        #expect(panel.frame.origin == NSPoint(x: 100, y: 100))

        // Cancelling pending drag (as hide() does) leaves subsequent mouseUp harmless.
        panel.sendEvent(down)
        panel.cancelPendingDrag()
        panel.sendEvent(up)
        #expect(dragCallbackCount == 0)
    }

    @Test("Transient modes do not overwrite lastPanelOrigin while rememberLastPosition persists, restores, and clamps it")
    func dragPersistenceAndPositioningModes() throws {
        let mainScreen = PanelScreen(
            frame: CGRect(x: 0, y: 0, width: 1440, height: 900),
            visibleFrame: CGRect(x: 0, y: 24, width: 1440, height: 876)
        )
        let externalScreen = PanelScreen(
            frame: CGRect(x: 1440, y: 0, width: 1920, height: 1080),
            visibleFrame: CGRect(x: 1440, y: 0, width: 1920, height: 1055)
        )
        let (harness, _) = try makeHarness(
            screens: [mainScreen, externalScreen],
            mouseLocation: CGPoint(x: 720, y: 700),
            textCursorRect: CGRect(x: 600, y: 650, width: 4, height: 16)
        )
        defer { harness.cleanUp() }

        let controller = harness.controller

        // Transient modes (.followCursor / .screenCenter / .belowMenuBar) never overwrite
        // lastPanelOrigin and always re-open according to their own rule.
        for mode in [PanelPositionMode.followCursor, .screenCenter, .belowMenuBar] {
            harness.preferences.setPanelPositionMode(mode)
            controller.show()
            RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.2))
            controller.recordUserDraggedOrigin(CGPoint(x: 90, y: 110))
            #expect(harness.preferences.preferences.lastPanelOrigin == nil)
            controller.hide(restoreFocus: false)

            controller.show()
            RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.2))
            let expected = PanelPositioner.panelFrame(
                size: FloatingPanelController.panelSize,
                mode: mode,
                textCursor: mode == .followCursor ? harness.cursor.rect : nil,
                mouseLocation: harness.mouse.mouseLocation,
                screens: harness.screens.panelScreens
            )
            #expect(try #require(controller.panelFrame).origin == expected.origin)
            controller.hide(restoreFocus: false)
        }

        // Remember mode without any saved coordinate falls back to screen center.
        harness.preferences.setPanelPositionMode(.rememberLastPosition)
        #expect(harness.preferences.preferences.lastPanelOrigin == nil)
        controller.show()
        RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.2))
        let centerExpected = PanelPositioner.panelFrame(
            size: FloatingPanelController.panelSize,
            mode: .screenCenter,
            textCursor: nil,
            mouseLocation: harness.mouse.mouseLocation,
            screens: harness.screens.panelScreens
        )
        #expect(try #require(controller.panelFrame).origin == centerExpected.origin)

        // Dragging and re-opening in rememberLastPosition persists and restores the saved coordinate.
        let externalOrigin = CGPoint(x: 2300, y: 220)
        controller.recordUserDraggedOrigin(externalOrigin)
        #expect(harness.preferences.preferences.lastPanelOrigin == PanelOrigin(externalOrigin))
        controller.hide(restoreFocus: false)

        controller.show()
        RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.2))
        #expect(try #require(controller.panelFrame).origin == externalOrigin)
        controller.hide(restoreFocus: false)

        // When the external display disconnects, re-opening clamps back into the main display visibleFrame.
        harness.screens.panelScreens = [mainScreen]
        controller.show()
        RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.2))
        let clampedFrame = try #require(controller.panelFrame)
        #expect(mainScreen.visibleFrame.contains(clampedFrame))
        #expect(clampedFrame.origin == CGPoint(x: 1440 - FloatingPanelController.panelSize.width, y: 220))
    }

    @Test("Side preview follows panel moves in real time, flips left near right edge, and clamps to visible frame")
    func sidePreviewFollowsPanelMove() throws {
        let mainScreen = PanelScreen(
            frame: CGRect(x: 0, y: 0, width: 1440, height: 900),
            visibleFrame: CGRect(x: 0, y: 24, width: 1440, height: 876)
        )
        let (harness, _) = try makeHarness(
            texts: ["preview target"],
            screens: [mainScreen]
        )
        defer { harness.cleanUp() }

        let controller = harness.controller
        harness.preferences.setPanelPositionMode(.rememberLastPosition)
        harness.preferences.setLastPanelOrigin(PanelOrigin(x: 180, y: 240))
        controller.show()
        RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.2))

        // Open Space preview while positioned on the left half -> preview appears on the right.
        controller.perform(harness.state.handle(.space))
        #expect(controller.isPreviewShown)
        let initialPreview = try #require(controller.previewFrame)
        #expect(initialPreview.minX == 180 + FloatingPanelController.panelSize.width + PanelPositioner.defaultGap)
        #expect(initialPreview.minY == 240)

        // Move panel near the right edge -> didMoveNotification triggers live follow and flips preview to the left.
        let rightEdgeFrame = CGRect(
            origin: CGPoint(x: 1000, y: 380),
            size: FloatingPanelController.panelSize
        )
        controller.movePanel(to: rightEdgeFrame)
        let flippedPreview = try #require(controller.previewFrame)
        #expect(flippedPreview.minX == 1000 - PanelPositioner.defaultGap - PreviewPopoverController.size.width)
        #expect(flippedPreview.minY == 380)
        #expect(mainScreen.visibleFrame.contains(flippedPreview))

        // Move panel near top-right corner -> preview stays flipped left and clamps within visibleFrame.maxY.
        let topCornerFrame = CGRect(
            origin: CGPoint(x: 1020, y: 450),
            size: FloatingPanelController.panelSize
        )
        controller.movePanel(to: topCornerFrame)
        let clampedPreview = try #require(controller.previewFrame)
        #expect(clampedPreview.maxY == mainScreen.visibleFrame.maxY)
        #expect(mainScreen.visibleFrame.contains(clampedPreview))
    }
}
