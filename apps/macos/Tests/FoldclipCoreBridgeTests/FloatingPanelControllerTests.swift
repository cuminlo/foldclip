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
private final class TestScheduler {
    private struct Entry {
        let id: UUID
        let fireTime: Duration
        let action: @MainActor () -> Void
        var cancelled = false
    }

    private var now: Duration = .zero
    private var entries: [Entry] = []

    func schedule(_ delay: Duration, action: @escaping @MainActor () -> Void) -> FloatingPanelController.CancelHandle {
        let id = UUID()
        entries.append(Entry(id: id, fireTime: now + delay, action: action))
        return { [weak self] in
            guard let self, let index = self.entries.firstIndex(where: { $0.id == id }) else { return }
            self.entries[index].cancelled = true
        }
    }

    func advance(by delta: Duration) {
        now += delta
        while true {
            let ready = entries.enumerated()
                .filter { !$0.element.cancelled && $0.element.fireTime <= now }
                .min { $0.element.fireTime < $1.element.fireTime }
            guard let (index, entry) = ready else { break }
            entries.remove(at: index)
            entry.action()
        }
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
        let scheduler: TestScheduler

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
        let scheduler = TestScheduler()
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
        dependencies.scheduleDelay = { delay, action in scheduler.schedule(delay, action: action) }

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
                clock: clock,
                scheduler: scheduler
            ),
            createdGroups
        )
    }

    @Test("Single click selects main rows without pasting, opens group flyout immediately, and flyout single click pastes")
    func singleClickSelectsMainRowsAndFlyoutClickPastes() throws {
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
        controller.show(mode: .history)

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

        // Single-click fold group header (index 2) opens its flyout immediately; main rows stay unchanged.
        harness.clock.now += 0.50
        controller.click(index: 2)
        #expect(state.expandedFoldGroupIndex != nil)
        #expect(controller.isFlyoutShown)
        #expect(state.rows.count == 3)
        #expect(state.flyoutRows.count == 2)
        #expect(state.selectedIndex == 2)
        #expect(harness.autoPaste.autoPasteRequests.isEmpty)

        // Single-click inside flyout pastes immediately and closes the panel + flyout.
        let expectedClipText = try harness.store.clipText(relativePath: try #require(state.flyoutRows[0].clip?.relativePath))
        controller.clickFlyout(index: 0)
        #expect(harness.autoPaste.autoPasteRequests.count == 1)
        #expect(harness.autoPaste.autoPasteRequests.first?.text == expectedClipText)
        #expect(!controller.isFlyoutShown)

        // Re-open in snippets mode, click group header, single-click flyout snippet pastes immediately.
        controller.show(mode: .snippets)
        harness.clock.now += 0.50
        controller.click(index: 0)
        #expect(state.expandedSnippetGroupId == groups[0].id)
        #expect(controller.isFlyoutShown)
        #expect(state.selectedIndex == 0)

        controller.clickFlyout(index: 1)
        #expect(harness.autoPaste.autoPasteRequests.count == 2)
        #expect(harness.autoPaste.autoPasteRequests.last?.text == "Work body 2")
        #expect(!controller.isFlyoutShown)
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

    @Test("Group headers open flyout idempotently, switch to another group, and never paste on rapid clicks")
    func groupHeaderClickOpensIdempotentlyAndSwitchesGroups() throws {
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
        controller.show(mode: .history)

        // Click first Fold Group (index 1).
        controller.click(index: 1)
        guard case .foldGroup(let firstFold) = state.rows[1] else {
            Issue.record("Expected first foldGroup at index 1")
            return
        }
        #expect(state.expandedFoldGroupIndex == firstFold.index)
        #expect(controller.isFlyoutShown)
        #expect(state.selectedIndex == 1)

        // Rapid second click on the same Fold Group header keeps it open (idempotent) and never pastes.
        harness.clock.now += 0.10
        controller.click(index: 1)
        #expect(state.expandedFoldGroupIndex == firstFold.index)
        #expect(controller.isFlyoutShown)
        #expect(state.selectedIndex == 1)
        #expect(harness.autoPaste.autoPasteRequests.isEmpty)

        // Click second Fold Group header (index 2) -> switches flyout to group 2.
        harness.clock.now += 0.10
        controller.click(index: 2)
        #expect(state.expandedFoldGroupIndex != firstFold.index)
        #expect(state.expandedFoldGroupIndex != nil)
        #expect(controller.isFlyoutShown)
        #expect(state.selectedIndex == 2)
        if case .foldGroup(let expanded) = state.selectedRow {
            #expect(expanded.index == state.expandedFoldGroupIndex)
        } else {
            Issue.record("Expected selectedRow to remain on the clicked foldGroup header")
        }
        #expect(harness.autoPaste.autoPasteRequests.isEmpty)

        // Same check in Snippets mode: open Work, rapid re-click stays open, click Personal switches.
        controller.switchMode(.snippets)
        harness.clock.now += 0.50
        controller.click(index: 0)
        #expect(state.expandedSnippetGroupId == groups[0].id)
        #expect(controller.isFlyoutShown)
        #expect(state.selectedIndex == 0)

        harness.clock.now += 0.10
        controller.click(index: 0)
        #expect(state.expandedSnippetGroupId == groups[0].id)
        #expect(controller.isFlyoutShown)

        let personalIndex = try #require(state.snippetHeaderIndex(groups[1].id))
        harness.clock.now += 0.10
        controller.click(index: personalIndex)
        #expect(state.expandedSnippetGroupId == groups[1].id)
        #expect(controller.isFlyoutShown)
        #expect(state.selectedIndex == personalIndex)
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

    @Test("Hovering a group header opens flyout after 180ms idempotently for both Fold and Snippet groups")
    func hoverExpandsGroupAfterDelayIdempotently() throws {
        let (harness, groups) = try makeHarness(
            texts: (1...5).map { "clip-\($0)" },
            snippetGroupNames: ["Work", "Personal"],
            visibleHistory: 1,
            foldGroupSize: 2
        )
        defer { harness.cleanUp() }

        let controller = harness.controller
        let state = harness.state
        controller.show(mode: .history)

        // Hover first Fold Group (index 1): not open before 180ms, open at 180ms.
        controller.hover(index: 1, isHovering: true)
        harness.scheduler.advance(by: .milliseconds(170))
        #expect(!controller.isFlyoutShown)
        #expect(state.activeFlyoutGroup == nil)

        harness.scheduler.advance(by: .milliseconds(15))
        #expect(controller.isFlyoutShown)
        #expect(state.expandedFoldGroupIndex == 0)
        #expect(state.selectedIndex == 1)

        // Re-hovering the already open group past 180ms keeps it open (no reverse collapse).
        controller.hover(index: 1, isHovering: true)
        harness.scheduler.advance(by: .milliseconds(250))
        #expect(controller.isFlyoutShown)
        #expect(state.expandedFoldGroupIndex == 0)

        // Snippets mode hover opens Snippet Group after 180ms.
        controller.switchMode(.snippets)
        #expect(!controller.isFlyoutShown)
        controller.hover(index: 0, isHovering: true)
        harness.scheduler.advance(by: .milliseconds(180))
        #expect(controller.isFlyoutShown)
        #expect(state.expandedSnippetGroupId == groups[0].id)
    }

    @Test("Flyout grace period survives diagonal gap and brief adjacent row crossing, then switches or auto-closes cleanly")
    func hoverGracePeriodAndAutoClose() throws {
        let (harness, _) = try makeHarness(
            texts: (1...5).map { "clip-\($0)" },
            visibleHistory: 1,
            foldGroupSize: 2
        )
        defer { harness.cleanUp() }

        let controller = harness.controller
        let state = harness.state
        controller.show(mode: .history)

        // Open Fold Group 0 (index 1) via hover.
        controller.hover(index: 1, isHovering: true)
        harness.scheduler.advance(by: .milliseconds(180))
        #expect(state.expandedFoldGroupIndex == 0)
        #expect(controller.isFlyoutShown)

        // Move diagonally: leave group 0, graze group 1 for 50ms, then enter flyout before 240ms grace expires.
        controller.hover(index: 1, isHovering: false)
        controller.hover(index: 2, isHovering: true)
        harness.scheduler.advance(by: .milliseconds(50))
        controller.hover(index: 2, isHovering: false)
        controller.setPointerInsideFlyout(true)
        harness.scheduler.advance(by: .milliseconds(300))

        #expect(controller.isFlyoutShown)
        #expect(state.expandedFoldGroupIndex == 0)

        // Deliberately hover group 1 for 180ms -> switches flyout to group 1.
        controller.setPointerInsideFlyout(false)
        controller.hover(index: 2, isHovering: true)
        harness.scheduler.advance(by: .milliseconds(180))
        #expect(controller.isFlyoutShown)
        #expect(state.expandedFoldGroupIndex == 1)

        // Move to a non-group row (index 0) -> auto-closes after grace delay.
        controller.hover(index: 2, isHovering: false)
        controller.hover(index: 0, isHovering: true)
        harness.scheduler.advance(by: .milliseconds(250))
        #expect(!controller.isFlyoutShown)
        #expect(state.activeFlyoutGroup == nil)

        // Open again, then leave both main panel and flyout -> auto-closes after grace delay.
        controller.click(index: 1)
        #expect(controller.isFlyoutShown)
        controller.setPointerInsideFlyout(true)
        controller.setPointerInsideFlyout(false)
        harness.scheduler.advance(by: .milliseconds(250))
        #expect(!controller.isFlyoutShown)
        #expect(state.activeFlyoutGroup == nil)
    }

    @Test("Hovering inside flyout moves flyout selection immediately and click pastes directly")
    func flyoutHoverAndClick() throws {
        let (harness, _) = try makeHarness(
            texts: ["older-1", "older-2", "recent-1"],
            visibleHistory: 1,
            foldGroupSize: 2
        )
        defer { harness.cleanUp() }

        let controller = harness.controller
        let state = harness.state
        controller.show(mode: .history)
        controller.click(index: 1)
        #expect(controller.isFlyoutShown)

        controller.hoverFlyout(index: 1, isHovering: true)
        #expect(state.focusTarget == .flyout)
        #expect(state.flyoutSelectedIndex == 1)

        let expectedPath = try #require(state.flyoutRows[1].clip?.relativePath)
        let expectedText = try harness.store.clipText(relativePath: expectedPath)
        controller.clickFlyout(index: 1)
        #expect(harness.autoPaste.autoPasteRequests.count == 1)
        #expect(harness.autoPaste.autoPasteRequests.first?.text == expectedText)
        #expect(!controller.isShown)
        #expect(!controller.isFlyoutShown)
    }

    @Test("Keyboard flyout flow is immune to stationary cursor and supports pin, delete, Cmd+S, and Esc")
    func keyboardFlyoutFlowAndMutations() throws {
        let (harness, _) = try makeHarness(
            texts: ["older-1", "older-2", "older-3", "recent-1"],
            visibleHistory: 1,
            foldGroupSize: 3
        )
        defer { harness.cleanUp() }

        let controller = harness.controller
        let state = harness.state
        controller.show(mode: .history)

        // Select Fold Group header and press → to open flyout.
        state.select(index: 1)
        controller.perform(state.handle(.right))
        #expect(controller.isFlyoutShown)
        #expect(state.focusTarget == .flyout)
        #expect(state.flyoutSelectedIndex == 0)

        // Stationary pointer does not auto-close keyboard-opened flyout.
        harness.scheduler.advance(by: .milliseconds(500))
        #expect(controller.isFlyoutShown)

        // Pin item 0 inside flyout -> flyout stays open, refreshes remaining 2 items, keeps focus in flyout.
        controller.perform(state.handle(.commandP))
        #expect(controller.isFlyoutShown)
        #expect(state.focusTarget == .flyout)
        #expect(state.flyoutRows.count == 2)

        // Delete item 0 inside flyout -> flyout stays open with remaining 1 item.
        controller.perform(state.handle(.optionDelete))
        #expect(controller.isFlyoutShown)
        #expect(state.flyoutRows.count == 1)

        // Cmd+S closes flyout and opens Save as Snippet form in main panel.
        controller.perform(state.handle(.commandS))
        #expect(!controller.isFlyoutShown)
        #expect(state.activeFlyoutGroup == nil)
        #expect(state.pendingSnippetSave != nil)
        state.cancelSnippetSave()

        // Re-open flyout and delete last item -> flyout closes automatically when group becomes empty.
        state.select(index: state.foldHeaderIndex(0)!)
        controller.perform(state.handle(.right))
        #expect(controller.isFlyoutShown)
        controller.perform(state.handle(.optionDelete))
        #expect(!controller.isFlyoutShown)
        #expect(state.focusTarget == .mainList)
    }

    @Test("Typing a search query or scrolling the main list immediately closes the flyout")
    func searchAndScrollCloseFlyout() throws {
        let (harness, _) = try makeHarness(
            texts: ["older-1", "older-2", "recent-1"],
            visibleHistory: 1,
            foldGroupSize: 2
        )
        defer { harness.cleanUp() }

        let controller = harness.controller
        controller.show(mode: .history)

        controller.click(index: 1)
        #expect(controller.isFlyoutShown)
        controller.setSearchText("older")
        #expect(!controller.isFlyoutShown)
        #expect(harness.state.activeFlyoutGroup == nil)

        controller.setSearchText("")
        controller.click(index: 1)
        #expect(controller.isFlyoutShown)
        controller.handleMainListScroll()
        #expect(!controller.isFlyoutShown)
        #expect(harness.state.activeFlyoutGroup == nil)
    }

    @Test("Flyout dismisses stale preview on open, places new preview on opposite side with outer fallback, and follows drags")
    func flyoutPreviewCoexistenceAndDragFollow() throws {
        let mainScreen = PanelScreen(
            frame: CGRect(x: 0, y: 0, width: 1440, height: 900),
            visibleFrame: CGRect(x: 0, y: 24, width: 1440, height: 876)
        )
        let (harness, _) = try makeHarness(
            texts: ["older-1", "older-2", "recent-1"],
            visibleHistory: 1,
            foldGroupSize: 2,
            screens: [mainScreen]
        )
        defer { harness.cleanUp() }

        let controller = harness.controller
        let state = harness.state
        harness.preferences.setPanelPositionMode(.rememberLastPosition)
        harness.preferences.setLastPanelOrigin(PanelOrigin(x: 420, y: 200))
        controller.show()
        RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.2))

        // Open Space preview on main panel row 0.
        controller.perform(state.handle(.space))
        #expect(controller.isPreviewShown)

        // Opening flyout dismisses the old main-panel preview and places flyout on the right.
        state.select(index: 1)
        controller.perform(state.handle(.right))
        #expect(controller.isFlyoutShown)
        #expect(!controller.isPreviewShown)
        #expect(controller.flyoutPlacement?.side == .right)

        // Pressing Space inside flyout opens preview on the opposite (left) side of main panel.
        controller.perform(state.handle(.space))
        #expect(controller.isPreviewShown)
        let panelFrame = try #require(controller.panelFrame)
        let oppositePreview = try #require(controller.previewFrame)
        #expect(oppositePreview.maxX <= panelFrame.minX)

        // Dragging main panel near the right edge flips flyout left and moves preview to outer left of flyout.
        controller.movePanel(to: CGRect(origin: CGPoint(x: 980, y: 300), size: FloatingPanelController.panelSize))
        let flippedFlyout = try #require(controller.flyoutPlacement)
        let outerLeftPreview = try #require(controller.previewFrame)
        #expect(flippedFlyout.side == .left)
        #expect(outerLeftPreview.maxX <= flippedFlyout.frame.minX)
        #expect(mainScreen.visibleFrame.contains(flippedFlyout.frame))
        #expect(mainScreen.visibleFrame.contains(outerLeftPreview))

        // Dragging main panel near the left edge flips flyout right and moves preview to outer right of flyout.
        controller.movePanel(to: CGRect(origin: CGPoint(x: 40, y: 300), size: FloatingPanelController.panelSize))
        let rightFlyout = try #require(controller.flyoutPlacement)
        let outerRightPreview = try #require(controller.previewFrame)
        #expect(rightFlyout.side == .right)
        #expect(outerRightPreview.minX >= rightFlyout.frame.maxX)
        #expect(mainScreen.visibleFrame.contains(rightFlyout.frame))
        #expect(mainScreen.visibleFrame.contains(outerRightPreview))

        // Closing flyout with ← also closes the flyout-driven preview.
        controller.perform(state.handle(.left))
        #expect(!controller.isFlyoutShown)
        #expect(!controller.isPreviewShown)
    }

    @Test("Out-of-order onHover(false) from previous row does not cancel new row hover or flyout Option+Hover preview")
    func outOfOrderHoverExitPreservesNewRow() throws {
        let (harness, _) = try makeHarness(
            texts: (1...5).map { "clip-\($0)" },
            visibleHistory: 1,
            foldGroupSize: 2
        )
        defer { harness.cleanUp() }

        let controller = harness.controller
        let state = harness.state
        controller.show(mode: .history)

        // Hover group 0 (index 1), then move to group 1 (index 2) with enter arriving before exit.
        controller.hover(index: 1, isHovering: true)
        harness.scheduler.advance(by: .milliseconds(180))
        #expect(state.expandedFoldGroupIndex == 0)

        controller.hover(index: 2, isHovering: true)
        controller.hover(index: 1, isHovering: false)
        harness.scheduler.advance(by: .milliseconds(180))
        #expect(controller.isFlyoutShown)
        #expect(state.expandedFoldGroupIndex == 1)

        // Move inside flyout with Option held: enter row 1 before exit row 0 does not dismiss preview.
        state.isOptionKeyDown = true
        controller.hoverFlyout(index: 0, isHovering: true)
        #expect(controller.isPreviewShown)
        controller.hoverFlyout(index: 1, isHovering: true)
        controller.hoverFlyout(index: 0, isHovering: false)
        #expect(state.flyoutSelectedIndex == 1)
        #expect(controller.isPreviewShown)
    }
}
