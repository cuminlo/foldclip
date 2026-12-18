import AppKit
import Foundation
import SwiftUI
import Testing
@testable import FoldclipCoreBridge

@MainActor
private func movePanel(_ controller: FloatingPanelController, to frame: CGRect) throws {
    let panel = try #require(NSApp.windows.compactMap { $0 as? FloatingPanel }.first { window in
        let hosting = window.contentView as? NSHostingView<FloatingPanelView>
        return hosting?.rootView.controller === controller
    })
    panel.setFrame(frame, display: true)
}

@MainActor
private final class RecordingAutoPaste: AutoPasteControlling {
    var autoPasteRequests: [AutoPasteRequest] = []
    var clipboardOnlyRequests: [AutoPasteRequest] = []
    var sequentialRequests: [AutoPasteRequest] = []

    func autoPaste(_ request: AutoPasteRequest) -> AutoPasteOutcome {
        autoPasteRequests.append(request)
        return AutoPasteOutcome(delivery: .clipboardAndPaste, notice: nil, promotedRelativePath: nil, changeCount: autoPasteRequests.count)
    }

    func fillClipboardOnly(_ request: AutoPasteRequest) -> AutoPasteOutcome {
        clipboardOnlyRequests.append(request)
        return AutoPasteOutcome(delivery: .clipboardOnly, notice: nil, promotedRelativePath: nil, changeCount: clipboardOnlyRequests.count)
    }

    func sequentialPaste(
        _ request: AutoPasteRequest,
        destination: SequentialPasteDestination,
        completion: @escaping @MainActor (AutoPasteOutcome) -> Void
    ) {
        sequentialRequests.append(request)
        completion(AutoPasteOutcome(
            delivery: destination == .clipboardOnly ? .clipboardOnly : .clipboardAndPaste,
            notice: nil,
            promotedRelativePath: nil,
            changeCount: sequentialRequests.count
        ))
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
private final class SuspendedPreviewLoader {
    struct Request {
        let selection: PanelSelection
        let kind: ClipKind?
        let complete: @MainActor (PreviewLoadOutcome) -> Void
    }

    private(set) var requests: [Request] = []
    private(set) var cancelCount = 0

    var loader: PreviewContentLoader {
        PreviewContentLoader { selection, kind, _, completion in
            self.requests.append(Request(selection: selection, kind: kind, complete: completion))
            return {
                self.cancelCount += 1
            }
        }
    }
}

@MainActor
@Suite("FloatingPanelController", .serialized)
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
        screens: [PanelScreen] = [
            PanelScreen(
                frame: CGRect(x: 0, y: 0, width: 1440, height: 900),
                visibleFrame: CGRect(x: 0, y: 25, width: 1440, height: 875)
            ),
        ],
        mouseLocation: CGPoint = CGPoint(x: 720, y: 500),
        textCursorRect: CGRect? = nil,
        previewContentLoader: PreviewContentLoader = .immediate,
        openSnippetManagement: @escaping () -> Void = {},
        openURL: @escaping (URL) -> Void = { _ in }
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
        dependencies.scheduleDelay = { delay, action in scheduler.schedule(delay, action: action) }
        dependencies.openSnippetManagement = openSnippetManagement
        dependencies.openURL = openURL

        let controller = FloatingPanelController(
            state: state,
            dependencies: dependencies,
            preview: PreviewPopoverController(contentLoader: previewContentLoader)
        )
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
                scheduler: scheduler
            ),
            createdGroups
        )
    }

    @Test("Single click on main Clip/Snippet pastes immediately, group header opens flyout, and flyout single click pastes")
    func singleClickPastesMainRowsAndOpensGroupFlyout() throws {
        let (harness, groups) = try makeHarness(
            texts: ["older-1", "older-2", "recent-1"],
            pinnedTexts: ["pinned-1"],
            snippetGroupNames: ["Work"],
            visibleHistory: 1,
            foldGroupSize: 2
        )
        defer { harness.cleanUp() }

        let state = harness.state
        let controller = harness.controller
        controller.show(mode: .history)

        // Expected rows: [0: pinned, 1: recent, 2: foldGroup]
        #expect(state.rows.count == 3)
        #expect(state.selectedIndex == 0)

        // Single-click recent row (index 1) pastes immediately and closes the panel.
        let recentText = try harness.store.clipText(relativePath: try #require(state.rows[1].clip?.relativePath))
        controller.click(index: 1)
        #expect(state.selectedIndex == 1)
        #expect(harness.autoPaste.autoPasteRequests.count == 1)
        #expect(harness.autoPaste.autoPasteRequests.last?.text == recentText)
        #expect(!controller.isShown)

        // Re-open and single-click pinned row (index 0) -> pastes immediately.
        controller.show(mode: .history)
        let pinnedText = try harness.store.clipText(relativePath: try #require(state.rows[0].clip?.relativePath))
        controller.click(index: 0)
        #expect(harness.autoPaste.autoPasteRequests.count == 2)
        #expect(harness.autoPaste.autoPasteRequests.last?.text == pinnedText)
        #expect(!controller.isShown)

        // Re-open and single-click fold group header (index 2) -> opens flyout immediately without pasting.
        controller.show(mode: .history)
        controller.click(index: 2)
        #expect(state.expandedFoldGroupIndex != nil)
        #expect(controller.isFlyoutShown)
        #expect(state.rows.count == 3)
        #expect(state.flyoutRows.count == 2)
        #expect(state.selectedIndex == 2)
        #expect(harness.autoPaste.autoPasteRequests.count == 2)

        // Single-click inside flyout pastes immediately and closes panel + flyout.
        let expectedClipText = try harness.store.clipText(relativePath: try #require(state.flyoutRows[0].clip?.relativePath))
        controller.clickFlyout(index: 0)
        #expect(harness.autoPaste.autoPasteRequests.count == 3)
        #expect(harness.autoPaste.autoPasteRequests.last?.text == expectedClipText)
        #expect(!controller.isFlyoutShown)
        #expect(!controller.isShown)

        // Re-open in snippets mode, click group header, single-click flyout snippet pastes immediately.
        controller.show(mode: .snippets)
        controller.click(index: 0)
        #expect(state.expandedSnippetGroupId == groups[0].id)
        #expect(controller.isFlyoutShown)
        #expect(state.selectedIndex == 0)

        controller.clickFlyout(index: 1)
        #expect(harness.autoPaste.autoPasteRequests.count == 4)
        #expect(harness.autoPaste.autoPasteRequests.last?.text == "Work body 2")
        #expect(!controller.isFlyoutShown)

        // Re-open in snippets mode, search flat snippet results, single-click pastes immediately.
        controller.show(mode: .snippets)
        controller.setSearchText("Work-1")
        #expect(state.rows.count == 1)
        controller.click(index: 0)
        #expect(harness.autoPaste.autoPasteRequests.count == 5)
        #expect(harness.autoPaste.autoPasteRequests.last?.text == "Work body 1")
        #expect(!controller.isShown)
    }

    @Test("Group headers open flyout idempotently, switch to another group, and never paste on rapid clicks")
    func groupHeaderClickOpensIdempotentlyAndSwitchesGroups() throws {
        let (harness, groups) = try makeHarness(
            texts: (1...5).map { "clip-\($0)" },
            snippetGroupNames: ["Work", "Personal"],
            visibleHistory: 1,
            foldGroupSize: 2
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
        controller.click(index: 1)
        #expect(state.expandedFoldGroupIndex == firstFold.index)
        #expect(controller.isFlyoutShown)
        #expect(state.selectedIndex == 1)
        #expect(harness.autoPaste.autoPasteRequests.isEmpty)

        // Click second Fold Group header (index 2) -> switches flyout to group 2.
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
        controller.click(index: 0)
        #expect(state.expandedSnippetGroupId == groups[0].id)
        #expect(controller.isFlyoutShown)
        #expect(state.selectedIndex == 0)

        controller.click(index: 0)
        #expect(state.expandedSnippetGroupId == groups[0].id)
        #expect(controller.isFlyoutShown)

        let personalIndex = try #require(state.snippetHeaderIndex(groups[1].id))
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

    @Test("The header's manage-snippets action forwards to the injected dependency once")
    func openSnippetManagementForwardsToDependency() throws {
        var opened = 0
        let (harness, _) = try makeHarness(openSnippetManagement: { opened += 1 })
        defer { harness.cleanUp() }

        harness.controller.openSnippetManagement()

        #expect(opened == 1)
    }

    @Test("The toast's「打开系统设置…」action opens the Accessibility privacy pane through the injected opener")
    func accessibilityToastActionOpensSettings() throws {
        var opened: [URL] = []
        let (harness, _) = try makeHarness(openURL: { opened.append($0) })
        defer { harness.cleanUp() }

        harness.controller.perform(.openAccessibilitySettings)

        #expect(opened == [PreferencesViewModel.accessibilitySettingsURL])
    }

    @Test("Panel confirm keeps the「打开系统设置…」action on the Accessibility fallback toast")
    func accessibilityFallbackKeepsToastAction() throws {
        let (harness, _) = try makeHarness()
        defer { harness.cleanUp() }

        let message = harness.controller.notice(
            for: AutoPasteOutcome(delivery: .clipboardOnly, notice: .accessibilityNotGranted, promotedRelativePath: nil, changeCount: 7),
            clipboardOnly: false,
            isImage: false,
            isFile: false
        )

        #expect(message == ToastMessage("已复制 — 请在「系统设置 › 隐私与安全性 › 辅助功能」中允许 Foldclip 以启用自动粘贴", action: .openAccessibilitySettings))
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
        try movePanel(controller, to: rightEdgeFrame)
        let flippedPreview = try #require(controller.previewFrame)
        #expect(flippedPreview.minX == 1000 - PanelPositioner.defaultGap - PreviewPopoverController.size.width)
        #expect(flippedPreview.minY == 380)
        #expect(mainScreen.visibleFrame.contains(flippedPreview))

        // Move panel near top-right corner -> preview stays flipped left and clamps within visibleFrame.maxY.
        let topCornerFrame = CGRect(
            origin: CGPoint(x: 1020, y: 450),
            size: FloatingPanelController.panelSize
        )
        try movePanel(controller, to: topCornerFrame)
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
        harness.mouse.mouseLocation = CGPoint(x: 724, y: 504)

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
        harness.mouse.mouseLocation = CGPoint(x: 724, y: 504)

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

    @Test("Keyboard-opened flyout closes after 240ms grace when hovering another main row")
    func keyboardOpenedFlyoutClosesAfterHoveringOtherMainRow() throws {
        let (harness, _) = try makeHarness(
            texts: ["older-1", "older-2", "recent-1"],
            visibleHistory: 1,
            foldGroupSize: 2
        )
        defer { harness.cleanUp() }

        let controller = harness.controller
        let state = harness.state
        controller.show(mode: .history)
        harness.mouse.mouseLocation = CGPoint(x: 724, y: 504)

        state.select(index: 1)
        controller.perform(state.handle(.right))
        #expect(controller.isFlyoutShown)
        #expect(state.focusTarget == .flyout)

        // Stationary pointer keeps the keyboard-opened flyout open.
        harness.scheduler.advance(by: .milliseconds(500))
        #expect(controller.isFlyoutShown)

        let flyoutHeader = try #require(state.foldHeaderIndex(0))
        controller.hover(index: 0, isHovering: true)
        #expect(state.focusTarget == .mainList)
        #expect(state.selectedIndex == 0)
        #expect(state.isMainRowHighlighted(at: 0))
        #expect(!state.isMainRowHighlighted(at: flyoutHeader))

        harness.scheduler.advance(by: .milliseconds(239))
        #expect(controller.isFlyoutShown)
        #expect(state.activeFlyoutGroup == .foldGroup(0))
        harness.scheduler.advance(by: .milliseconds(1))
        #expect(!controller.isFlyoutShown)
        #expect(state.activeFlyoutGroup == nil)
        #expect(state.selectedIndex == 0)
    }

    @Test("Keyboard-opened flyout closes after grace when pointer leaves another group header before the 180ms switch")
    func keyboardOpenedFlyoutHoverOtherGroupHeaderLeavesBeforeSwitch() throws {
        let (harness, groups) = try makeHarness(
            texts: (1...5).map { "clip-\($0)" },
            snippetGroupNames: ["Work", "Personal"],
            visibleHistory: 1,
            foldGroupSize: 2
        )
        defer { harness.cleanUp() }

        let controller = harness.controller
        let state = harness.state
        controller.show(mode: .snippets)
        harness.mouse.mouseLocation = CGPoint(x: 724, y: 504)

        let firstHeader = try #require(state.snippetHeaderIndex(groups[0].id))
        let secondHeader = try #require(state.snippetHeaderIndex(groups[1].id))
        state.select(index: firstHeader)
        controller.perform(state.handle(.right))
        #expect(controller.isFlyoutShown)
        #expect(state.expandedSnippetGroupId == groups[0].id)

        controller.hover(index: secondHeader, isHovering: true)
        #expect(state.focusTarget == .mainList)
        #expect(state.selectedIndex == secondHeader)
        #expect(state.isMainRowHighlighted(at: secondHeader))
        #expect(!state.isMainRowHighlighted(at: firstHeader))

        // Leaving before 180ms cancels the switch and starts the 240ms grace from the leave.
        harness.scheduler.advance(by: .milliseconds(100))
        #expect(controller.isFlyoutShown)
        controller.hover(index: secondHeader, isHovering: false)
        harness.scheduler.advance(by: .milliseconds(239))
        #expect(controller.isFlyoutShown)
        #expect(state.activeFlyoutGroup == .snippetGroup(groups[0].id))
        harness.scheduler.advance(by: .milliseconds(1))
        #expect(!controller.isFlyoutShown)
        #expect(state.activeFlyoutGroup == nil)
        #expect(state.selectedIndex == secondHeader)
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
        try movePanel(controller, to: CGRect(origin: CGPoint(x: 980, y: 300), size: FloatingPanelController.panelSize))
        let flippedFlyout = try #require(controller.flyoutPlacement)
        let outerLeftPreview = try #require(controller.previewFrame)
        #expect(flippedFlyout.side == .left)
        #expect(outerLeftPreview.maxX <= flippedFlyout.frame.minX)
        #expect(mainScreen.visibleFrame.contains(flippedFlyout.frame))
        #expect(mainScreen.visibleFrame.contains(outerLeftPreview))

        // Dragging main panel near the left edge flips flyout right and moves preview to outer right of flyout.
        try movePanel(controller, to: CGRect(origin: CGPoint(x: 40, y: 300), size: FloatingPanelController.panelSize))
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

    @Test("Out-of-order onHover(false) from previous row does not cancel new row hover or flyout hover preview")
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
        harness.mouse.mouseLocation = CGPoint(x: 724, y: 504)

        // Hover group 0 (index 1), then move to group 1 (index 2) with enter arriving before exit.
        controller.hover(index: 1, isHovering: true)
        harness.scheduler.advance(by: .milliseconds(180))
        #expect(state.expandedFoldGroupIndex == 0)

        controller.hover(index: 2, isHovering: true)
        controller.hover(index: 1, isHovering: false)
        harness.scheduler.advance(by: .milliseconds(180))
        #expect(controller.isFlyoutShown)
        #expect(state.expandedFoldGroupIndex == 1)

        // Move inside flyout: enter row 1 before exit row 0 does not dismiss or cancel switch timer.
        controller.hoverFlyout(index: 0, isHovering: true)
        harness.scheduler.advance(by: .milliseconds(200))
        #expect(controller.isPreviewShown)
        let row0Text = try harness.store.clipText(relativePath: try #require(state.flyoutRows[0].clip?.relativePath))
        let row1Text = try harness.store.clipText(relativePath: try #require(state.flyoutRows[1].clip?.relativePath))
        #expect(controller.previewText == row0Text)

        controller.hoverFlyout(index: 1, isHovering: true)
        controller.hoverFlyout(index: 0, isHovering: false)
        #expect(state.flyoutSelectedIndex == 1)
        harness.scheduler.advance(by: .milliseconds(80))
        #expect(controller.isPreviewShown)
        #expect(controller.previewText == row1Text)
    }

    @Test("Main list hover highlights without scrolling, ignores stationary pointer at show, and routes keyboard shortcuts to hovered row")
    func mainListHoverHighlightsAndIgnoresStationaryPointer() throws {
        let (harness, _) = try makeHarness(
            texts: ["older-1", "recent-1", "recent-2"],
            visibleHistory: 2,
            foldGroupSize: 1,
            mouseLocation: CGPoint(x: 720, y: 500)
        )
        defer { harness.cleanUp() }

        let controller = harness.controller
        let state = harness.state
        controller.show(mode: .history)
        let scrollCountAfterShow = state.selectionScrollRequestID

        // Stationary pointer at exact show() coordinates is ignored until pointer moves.
        controller.hover(index: 1, isHovering: true)
        harness.scheduler.advance(by: .milliseconds(250))
        #expect(state.selectedIndex == 0)
        #expect(!controller.isPreviewShown)

        // Moving pointer unlocks hover highlighting for both clip rows and group headers without scrolling.
        harness.mouse.mouseLocation = CGPoint(x: 726, y: 506)
        controller.hover(index: 1, isHovering: true)
        #expect(state.selectedIndex == 1)
        #expect(state.selectionScrollRequestID == scrollCountAfterShow)

        // Group header also highlights immediately on hover.
        controller.hover(index: 1, isHovering: false)
        controller.hover(index: 2, isHovering: true)
        #expect(state.selectedIndex == 2)
        #expect(state.selectionScrollRequestID == scrollCountAfterShow)

        // Hover row 1 and press Cmd+P -> pins the hovered row.
        controller.hover(index: 2, isHovering: false)
        controller.hover(index: 1, isHovering: true)
        let hoveredClip = try #require(state.rows[1].clip)
        controller.handleKey(.commandP)
        #expect(harness.store.overview?.pinned.contains(where: { $0.previewText == hoveredClip.previewText }) == true)
        #expect(harness.store.overview?.visibleHistory.contains(where: { $0.id == hoveredClip.id }) == false)

        // Hiding resets stationary pointer protection for the next show().
        controller.hide(restoreFocus: false)
        controller.show(mode: .history)
        controller.hover(index: 1, isHovering: true)
        #expect(state.selectedIndex == 0)
    }

    @Test("Hover preview opens at 200ms even for short text, ignores <200ms sweeps, and debounces row switches at 80ms")
    func hoverPreviewTimingAndSweepProtection() throws {
        let (harness, _) = try makeHarness(
            texts: ["ok", "second longer clip"],
            visibleHistory: 2
        )
        defer { harness.cleanUp() }

        let controller = harness.controller
        let state = harness.state
        controller.show(mode: .history)
        harness.mouse.mouseLocation = CGPoint(x: 725, y: 505)

        // Fast sweep across row 0 under 200ms neither opens preview nor loads full text.
        controller.hover(index: 0, isHovering: true)
        harness.scheduler.advance(by: .milliseconds(150))
        #expect(!controller.isPreviewShown)
        #expect(controller.previewText == nil)
        controller.hover(index: 0, isHovering: false)
        harness.scheduler.advance(by: .milliseconds(200))
        #expect(!controller.isPreviewShown)
        #expect(controller.previewText == nil)

        // Hover row 0 (short text "second longer clip" / "ok") -> opens at 200ms.
        let row0Text = try harness.store.clipText(relativePath: try #require(state.rows[0].clip?.relativePath))
        let row1Text = try harness.store.clipText(relativePath: try #require(state.rows[1].clip?.relativePath))
        controller.hover(index: 1, isHovering: true)
        harness.scheduler.advance(by: .milliseconds(190))
        #expect(!controller.isPreviewShown)
        harness.scheduler.advance(by: .milliseconds(10))
        #expect(controller.isPreviewShown)
        #expect(controller.previewText == row1Text)
        #expect(row1Text == "ok")

        // Switch to row 0 while preview is open -> waits 80ms debounce before updating.
        controller.hover(index: 1, isHovering: false)
        controller.hover(index: 0, isHovering: true)
        harness.scheduler.advance(by: .milliseconds(70))
        #expect(controller.previewText == row1Text)
        harness.scheduler.advance(by: .milliseconds(10))
        #expect(controller.isPreviewShown)
        #expect(controller.previewText == row0Text)
    }

    @Test("Hover preview places right by default, flips left near right edge, and avoids flyout side")
    func hoverPreviewPlacementAndFlyoutAvoidance() throws {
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
        harness.preferences.setPanelPositionMode(.rememberLastPosition)
        harness.preferences.setLastPanelOrigin(PanelOrigin(x: 180, y: 240))
        controller.show(mode: .history)
        RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.2))
        harness.mouse.mouseLocation = CGPoint(x: 725, y: 505)

        // Wide space on the right -> hover preview lands on the right.
        controller.hover(index: 0, isHovering: true)
        harness.scheduler.advance(by: .milliseconds(200))
        #expect(controller.isPreviewShown)
        let rightPreview = try #require(controller.previewFrame)
        #expect(rightPreview.minX == 180 + FloatingPanelController.panelSize.width + PanelPositioner.defaultGap)

        // Near right edge -> hover preview flips to left of main panel.
        try movePanel(controller, to: CGRect(origin: CGPoint(x: 1000, y: 240), size: FloatingPanelController.panelSize))
        let flippedPreview = try #require(controller.previewFrame)
        #expect(flippedPreview.maxX <= 1000)
        #expect(mainScreen.visibleFrame.contains(flippedPreview))

        // Centered panel with flyout open on right -> hovering flyout item places preview on opposite (left) side.
        controller.hide(restoreFocus: false)
        harness.preferences.setLastPanelOrigin(PanelOrigin(x: 420, y: 240))
        controller.show(mode: .history)
        RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.2))
        harness.mouse.mouseLocation = CGPoint(x: 725, y: 505)
        controller.click(index: 1)
        #expect(controller.flyoutPlacement?.side == .right)

        controller.hoverFlyout(index: 0, isHovering: true)
        harness.scheduler.advance(by: .milliseconds(200))
        #expect(controller.isPreviewShown)
        let panelFrame = try #require(controller.panelFrame)
        let flyoutPreview = try #require(controller.previewFrame)
        #expect(flyoutPreview.maxX <= panelFrame.minX)
        #expect(mainScreen.visibleFrame.contains(flyoutPreview))
    }

    @Test("240ms grace period lets pointer enter preview and closes + releases content after leaving")
    func hoverPreviewGracePeriodAndMemoryRelease() throws {
        let (harness, _) = try makeHarness(
            texts: ["older-1", "recent-1"],
            visibleHistory: 1,
            foldGroupSize: 1
        )
        defer { harness.cleanUp() }

        let controller = harness.controller
        let state = harness.state
        controller.show(mode: .history)
        harness.mouse.mouseLocation = CGPoint(x: 725, y: 505)

        // Open hover preview on row 0.
        let expectedText = try harness.store.clipText(relativePath: try #require(state.rows[0].clip?.relativePath))
        controller.hover(index: 0, isHovering: true)
        harness.scheduler.advance(by: .milliseconds(200))
        #expect(controller.isPreviewShown)
        #expect(controller.previewText == expectedText)

        // Leave row and enter preview within 240ms -> stays open indefinitely.
        controller.hover(index: 0, isHovering: false)
        harness.scheduler.advance(by: .milliseconds(120))
        #expect(controller.isPreviewShown)
        controller.setPointerInsidePreview(true)
        harness.scheduler.advance(by: .milliseconds(400))
        #expect(controller.isPreviewShown)
        #expect(controller.previewText == expectedText)

        // Leave preview -> stays open for <240ms, closes and drops text at 240ms.
        controller.setPointerInsidePreview(false)
        harness.scheduler.advance(by: .milliseconds(220))
        #expect(controller.isPreviewShown)
        harness.scheduler.advance(by: .milliseconds(25))
        #expect(!controller.isPreviewShown)
        #expect(controller.previewText == nil)

        // Entering preview from flyout keeps both flyout and preview alive until leaving preview.
        controller.click(index: 1)
        controller.hoverFlyout(index: 0, isHovering: true)
        harness.scheduler.advance(by: .milliseconds(200))
        #expect(controller.isFlyoutShown)
        #expect(controller.isPreviewShown)

        controller.hoverFlyout(index: 0, isHovering: false)
        controller.setPointerInsideFlyout(false)
        controller.setPointerInsidePreview(true)
        harness.scheduler.advance(by: .milliseconds(400))
        #expect(controller.isFlyoutShown)
        #expect(controller.isPreviewShown)

        controller.setPointerInsidePreview(false)
        harness.scheduler.advance(by: .milliseconds(250))
        #expect(!controller.isFlyoutShown)
        #expect(!controller.isPreviewShown)
        #expect(controller.previewText == nil)
    }

    @Test("Group header hover, list scroll, search input, mode switch, and hide immediately dismiss hover preview")
    func hoverPreviewDismissalTriggers() throws {
        let (harness, _) = try makeHarness(
            texts: ["older-1", "recent-1"],
            snippetGroupNames: ["Work"],
            visibleHistory: 1,
            foldGroupSize: 1
        )
        defer { harness.cleanUp() }

        let controller = harness.controller

        func openHoverPreviewOnRow0() {
            if !controller.isShown {
                controller.show(mode: .history)
            }
            harness.mouse.mouseLocation = CGPoint(x: 730, y: 510)
            controller.hover(index: 0, isHovering: true)
            harness.scheduler.advance(by: .milliseconds(200))
            #expect(controller.isPreviewShown)
        }

        // 1. Hovering group header immediately dismisses hover preview.
        openHoverPreviewOnRow0()
        controller.hover(index: 0, isHovering: false)
        controller.hover(index: 1, isHovering: true)
        #expect(!controller.isPreviewShown)
        #expect(controller.previewText == nil)
        controller.hover(index: 1, isHovering: false)

        // 2. Main list scroll immediately dismisses hover preview.
        openHoverPreviewOnRow0()
        controller.handleMainListScroll()
        #expect(!controller.isPreviewShown)
        #expect(controller.previewText == nil)

        // 3. Search input immediately dismisses hover preview.
        openHoverPreviewOnRow0()
        controller.setSearchText("recent")
        #expect(!controller.isPreviewShown)
        controller.setSearchText("")

        // 4. Mode switch immediately dismisses hover preview.
        openHoverPreviewOnRow0()
        controller.switchMode(.snippets)
        #expect(!controller.isPreviewShown)
        controller.switchMode(.history)

        // 5. Hide immediately dismisses hover preview and clears content.
        openHoverPreviewOnRow0()
        controller.hide(restoreFocus: false)
        #expect(!controller.isPreviewShown)
        #expect(controller.previewText == nil)
    }

    @Test("Keyboard navigation dismisses hover preview while Space toggles explicit preview that tracks Up/Down")
    func keyboardNavigationAndSpaceExplicitPreview() throws {
        let (harness, _) = try makeHarness(
            texts: ["older-1", "recent-1", "recent-2"],
            visibleHistory: 2,
            foldGroupSize: 1
        )
        defer { harness.cleanUp() }

        let controller = harness.controller
        let state = harness.state
        controller.show(mode: .history)
        harness.mouse.mouseLocation = CGPoint(x: 725, y: 505)

        let row0Text = try harness.store.clipText(relativePath: try #require(state.rows[0].clip?.relativePath))
        let row1Text = try harness.store.clipText(relativePath: try #require(state.rows[1].clip?.relativePath))

        // Hover preview opens -> pressing ↓ dismisses hover preview.
        controller.hover(index: 0, isHovering: true)
        harness.scheduler.advance(by: .milliseconds(200))
        #expect(controller.isPreviewShown)
        controller.handleKey(.down)
        #expect(!controller.isPreviewShown)
        #expect(state.selectedIndex == 1)

        // Hover preview opens on row 0 -> pressing Space upgrades it to explicit, pressing Space again closes it.
        controller.hover(index: 0, isHovering: true)
        harness.scheduler.advance(by: .milliseconds(200))
        #expect(controller.isPreviewShown)
        controller.handleKey(.space)
        #expect(controller.isPreviewShown)
        controller.hover(index: 0, isHovering: false)
        harness.scheduler.advance(by: .milliseconds(300))
        #expect(controller.isPreviewShown)
        controller.handleKey(.space)
        #expect(!controller.isPreviewShown)

        // Explicit Space preview on row 0 -> ↓ refreshes preview to row 1 -> ↓ onto Fold Group closes preview.
        controller.handleKey(.space)
        #expect(controller.isPreviewShown)
        #expect(controller.previewText == row0Text)

        controller.handleKey(.down)
        #expect(state.selectedIndex == 1)
        #expect(controller.isPreviewShown)
        #expect(controller.previewText == row1Text)

        controller.handleKey(.down)
        #expect(state.selectedIndex == 2)
        #expect(state.rows[2].isGroupHeader)
        #expect(!controller.isPreviewShown)
        #expect(controller.previewText == nil)

        // Hovering another row while Space explicit preview is open does not downgrade it to hover preview.
        controller.handleKey(.up)
        controller.handleKey(.space)
        #expect(controller.isPreviewShown)
        #expect(controller.previewText == row1Text)
        controller.hover(index: 0, isHovering: true)
        harness.scheduler.advance(by: .milliseconds(250))
        controller.hover(index: 0, isHovering: false)
        harness.scheduler.advance(by: .milliseconds(300))
        #expect(controller.isPreviewShown)
        #expect(controller.previewText == row1Text)
        controller.handleKey(.space)
        #expect(!controller.isPreviewShown)

        // Dismissing preview while pointer is inside preview resets isPointerInPreview for later hover previews.
        controller.hover(index: 0, isHovering: true)
        harness.scheduler.advance(by: .milliseconds(200))
        #expect(controller.isPreviewShown)
        controller.setPointerInsidePreview(true)
        controller.handleMainListScroll()
        #expect(!controller.isPreviewShown)

        controller.hover(index: 0, isHovering: true)
        harness.scheduler.advance(by: .milliseconds(200))
        #expect(controller.isPreviewShown)
        controller.hover(index: 0, isHovering: false)
        harness.scheduler.advance(by: .milliseconds(250))
        #expect(!controller.isPreviewShown)
    }

    @Test("Preview truncates >64KB text on UTF-8 character boundaries while preserving full paste payload")
    func previewTruncationBoundariesAndFullPasteIntegrity() throws {
        // 1. Exact 64 KB multi-byte Chinese + ASCII text stays untruncated.
        let exactLimitPrefix = String(repeating: "中", count: 21_845) // 21,845 * 3 = 65,535 bytes
        let exact64KB = exactLimitPrefix + "a" // 65,536 bytes exact
        #expect(exact64KB.utf8.count == PreviewPopoverController.maxPreviewTextBytes)
        let exactResult = PreviewPopoverController.truncatePreviewText(exact64KB)
        #expect(!exactResult.isTruncated)
        #expect(exactResult.text == exact64KB)

        // 2. >64 KB text where a 3-byte Chinese scalar and a 4-byte emoji straddle the 64 KB boundary.
        let chineseBoundaryInput = String(repeating: "a", count: PreviewPopoverController.maxPreviewTextBytes - 1) + "中文尾"
        let chineseResult = PreviewPopoverController.truncatePreviewText(chineseBoundaryInput)
        #expect(chineseResult.isTruncated)
        #expect(chineseResult.text.utf8.count == PreviewPopoverController.maxPreviewTextBytes - 1)
        #expect(chineseResult.text == String(repeating: "a", count: PreviewPopoverController.maxPreviewTextBytes - 1))
        #expect(String(decoding: Data(chineseResult.text.utf8), as: UTF8.self) == chineseResult.text)

        let emojiBoundaryInput = String(repeating: "b", count: PreviewPopoverController.maxPreviewTextBytes - 2) + "😀尾巴"
        let emojiResult = PreviewPopoverController.truncatePreviewText(emojiBoundaryInput)
        #expect(emojiResult.isTruncated)
        #expect(emojiResult.text.utf8.count == PreviewPopoverController.maxPreviewTextBytes - 2)
        #expect(emojiResult.text == String(repeating: "b", count: PreviewPopoverController.maxPreviewTextBytes - 2))

        // 3. Multi-line >64 KB text truncates safely.
        let multilineInput = (0..<3_000).map { "line-\($0): 中文测试内容" }.joined(separator: "\n")
        #expect(multilineInput.utf8.count > PreviewPopoverController.maxPreviewTextBytes)
        let multilineResult = PreviewPopoverController.truncatePreviewText(multilineInput)
        #expect(multilineResult.isTruncated)
        #expect(multilineResult.text.utf8.count <= PreviewPopoverController.maxPreviewTextBytes)
        #expect(multilineResult.text.utf8.count >= PreviewPopoverController.maxPreviewTextBytes - 4)
        #expect(String(decoding: Data(multilineResult.text.utf8), as: UTF8.self) == multilineResult.text)

        // 4. End-to-end controller preview vs full paste integrity on a >64 KB single-line clip.
        let oversizedSingleLine = String(repeating: "X", count: PreviewPopoverController.maxPreviewTextBytes - 1) + "🎉" + String(repeating: "Y", count: 8_192)
        let (harness, _) = try makeHarness(texts: [oversizedSingleLine])
        defer { harness.cleanUp() }

        let controller = harness.controller
        controller.show(mode: .history)
        controller.handleKey(.space)
        #expect(controller.isPreviewShown)
        #expect(controller.previewIsTruncated)
        #expect((controller.previewText?.utf8.count ?? 0) <= PreviewPopoverController.maxPreviewTextBytes)
        #expect(controller.previewText == String(repeating: "X", count: PreviewPopoverController.maxPreviewTextBytes - 1))

        // Clicking / pasting still sends the complete >64 KB original text.
        controller.click(index: 0)
        #expect(harness.autoPaste.autoPasteRequests.count == 1)
        #expect(harness.autoPaste.autoPasteRequests[0].text == oversizedSingleLine)
    }

    @Test("Async preview cancels stale loads on target switch, dismiss, and hide without overwriting state")
    func previewAsyncRaceCancellationAndDismissDiscard() throws {
        let suspended = SuspendedPreviewLoader()
        let (harness, _) = try makeHarness(
            texts: ["item-A", "item-B"],
            previewContentLoader: suspended.loader
        )
        defer { harness.cleanUp() }

        let controller = harness.controller
        controller.show(mode: .history)

        // Open explicit preview on row 0 (pending).
        controller.handleKey(.space)
        #expect(controller.isPreviewShown)
        #expect(controller.previewIsLoading)
        #expect(controller.previewText == nil)
        #expect(suspended.requests.count == 1)

        // Switch to row 1 while row 0 is still pending -> cancels request 0 and starts request 1.
        controller.handleKey(.down)
        #expect(suspended.cancelCount == 1)
        #expect(suspended.requests.count == 2)
        #expect(controller.previewIsLoading)

        // Stale request 0 finishes late -> discarded, does not overwrite row 1.
        suspended.requests[0].complete(.text("stale-A", isTruncated: true))
        #expect(controller.previewText == nil)
        #expect(!controller.previewIsTruncated)
        #expect(controller.previewIsLoading)

        // Request 1 finishes -> populates row 1.
        suspended.requests[1].complete(.text("fresh-B", isTruncated: false))
        #expect(controller.previewText == "fresh-B")
        #expect(!controller.previewIsLoading)

        // Move back to row 0 (starts request 2), then dismiss -> cancels request 2 and ignores late completion.
        controller.handleKey(.up)
        #expect(suspended.requests.count == 3)
        #expect(controller.previewIsLoading)
        controller.previewController.dismiss()
        #expect(suspended.cancelCount == 2)
        #expect(!controller.isPreviewShown)
        #expect(!controller.previewIsLoading)

        suspended.requests[2].complete(.text("zombie-A", isTruncated: false))
        #expect(controller.previewText == nil)
        #expect(controller.previewImage == nil)
        #expect(controller.previewFailureText == nil)

        // Repeat with hide() while a request is pending.
        controller.handleKey(.space)
        #expect(suspended.requests.count == 4)
        #expect(controller.previewIsLoading)
        controller.hide(restoreFocus: false)
        #expect(suspended.cancelCount == 3)
        #expect(!controller.isPreviewShown)
        suspended.requests[3].complete(.image(NSImage(size: NSSize(width: 10, height: 10))))
        #expect(controller.previewImage == nil)
        #expect(controller.previewText == nil)
    }

    @Test("Preview handles async failure, valid PNG decoding, corrupted image decoding, and live background loading")
    func previewErrorAndImagePaths() async throws {
        // 1. Suspended failure outcome sets failureText cleanly.
        let suspended = SuspendedPreviewLoader()
        let (failHarness, _) = try makeHarness(
            texts: ["clip-1"],
            previewContentLoader: suspended.loader
        )
        defer { failHarness.cleanUp() }

        failHarness.controller.show(mode: .history)
        failHarness.controller.handleKey(.space)
        #expect(suspended.requests.count == 1)
        suspended.requests[0].complete(.failure("模拟读取失败"))
        #expect(failHarness.controller.previewFailureText == "模拟读取失败")
        #expect(failHarness.controller.previewText == nil)
        #expect(failHarness.controller.previewImage == nil)
        #expect(!failHarness.controller.previewIsLoading)

        // 2. Corrupted image outcome via loader failure path.
        failHarness.controller.handleKey(.space)
        failHarness.controller.handleKey(.space)
        #expect(suspended.requests.count == 2)
        suspended.requests[1].complete(.failure("无法解码该图片。"))
        #expect(failHarness.controller.previewFailureText == "无法解码该图片。")
        #expect(failHarness.controller.previewImage == nil)

        // 3. Valid PNG image clip via immediate loader decodes into NSImage.
        let (imageHarness, _) = try makeHarness(texts: [])
        defer { imageHarness.cleanUp() }
        _ = try imageHarness.store.writeImage(pngData: TestFixtures.pngData(), sidecar: .disabled)
        imageHarness.store.refresh()
        imageHarness.controller.syncStore()
        imageHarness.state.prepareForDisplay(mode: .history)

        imageHarness.controller.show(mode: .history)
        imageHarness.controller.handleKey(.space)
        #expect(imageHarness.controller.isPreviewShown)
        #expect(imageHarness.controller.previewImage != nil)
        #expect(imageHarness.controller.previewFailureText == nil)
        #expect(imageHarness.controller.previewText == nil)
        #expect(!imageHarness.controller.previewIsTruncated)

        // 4. Live async PreviewContentLoader.live reads text and image clips off the main thread.
        let (liveHarness, _) = try makeHarness(
            texts: ["live async text"],
            previewContentLoader: .live
        )
        defer { liveHarness.cleanUp() }
        _ = try liveHarness.store.writeImage(pngData: TestFixtures.pngData(), sidecar: .disabled)
        liveHarness.store.refresh()
        liveHarness.controller.syncStore()
        liveHarness.state.prepareForDisplay(mode: .history)

        liveHarness.controller.show(mode: .history)
        liveHarness.controller.handleKey(.space)
        let deadline1 = Date().addingTimeInterval(2.0)
        while liveHarness.controller.previewIsLoading && Date() < deadline1 {
            try await Task.sleep(for: .milliseconds(10))
        }
        #expect(!liveHarness.controller.previewIsLoading)
        #expect(liveHarness.controller.previewImage != nil)

        liveHarness.controller.handleKey(.down)
        let deadline2 = Date().addingTimeInterval(2.0)
        while liveHarness.controller.previewIsLoading && Date() < deadline2 {
            try await Task.sleep(for: .milliseconds(10))
        }
        #expect(!liveHarness.controller.previewIsLoading)
        #expect(liveHarness.controller.previewText == "live async text")

        // 5. Corrupted PNG file on disk surfaces decoding failure via live loader.
        if let imagePath = liveHarness.state.rows[0].clip?.relativePath,
           let syncPath = liveHarness.store.syncFolderPath
        {
            let fileURL = URL(fileURLWithPath: syncPath).appendingPathComponent(imagePath)
            try Data("corrupted-png-bytes".utf8).write(to: fileURL)
            liveHarness.store.trimMemory()
            liveHarness.controller.handleKey(.up)
            let deadline3 = Date().addingTimeInterval(2.0)
            while liveHarness.controller.previewIsLoading && Date() < deadline3 {
                try await Task.sleep(for: .milliseconds(10))
            }
            #expect(!liveHarness.controller.previewIsLoading)
            #expect(liveHarness.controller.previewImage == nil)
            #expect(liveHarness.controller.previewFailureText != nil)
        }
    }

    @Test("Preview uses TextKit 2 NSTextView, locks hosting sizingOptions, tracks hover via NSTrackingArea, and releases storage on dismiss")
    func previewMemoryReleaseAndAppKitViewContracts() throws {
        let sampleText = "AppKit TextKit 2 预览文本\n第二行内容"
        let (harness, _) = try makeHarness(texts: [sampleText])
        defer { harness.cleanUp() }

        let controller = harness.controller
        let preview = controller.previewController
        controller.show(mode: .history)
        harness.mouse.mouseLocation = CGPoint(x: 725, y: 505)

        // Trigger hover preview so NSTrackingArea grace period can also be exercised.
        controller.hover(index: 0, isHovering: true)
        harness.scheduler.advance(by: .milliseconds(200))
        #expect(controller.isPreviewShown)
        #expect(controller.previewText == sampleText)

        // Force SwiftUI layout so PreviewTextView creates NSScrollView + NSTextView.
        let hosting = try #require(preview.hostingView)
        hosting.layoutSubtreeIfNeeded()
        RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.02))

        // Hosting sizingOptions is locked and window maintains 340x480.
        #expect(hosting.sizingOptions.isEmpty)
        #expect(controller.previewFrame?.size == PreviewPopoverController.size)

        // NSTrackingArea is installed with expected options and drives the 240 ms grace period.
        let hasExpectedTrackingArea = hosting.trackingAreas.contains { area in
            area.options.contains(.mouseEnteredAndExited)
                && area.options.contains(.activeAlways)
                && area.options.contains(.inVisibleRect)
        }
        #expect(hasExpectedTrackingArea)

        // Verify NSTextView configuration (TextKit 2, read-only selectable, scanners disabled).
        let textView = try #require(preview.textView)
        #expect(textView.textLayoutManager != nil)
        #expect(!textView.isEditable)
        #expect(textView.isSelectable)
        #expect(!textView.isContinuousSpellCheckingEnabled)
        #expect(!textView.isGrammarCheckingEnabled)
        #expect(!textView.isAutomaticSpellingCorrectionEnabled)
        #expect(!textView.isAutomaticLinkDetectionEnabled)
        #expect(!textView.isAutomaticDataDetectionEnabled)
        #expect(!textView.isAutomaticTextReplacementEnabled)
        #expect(textView.string == sampleText)

        // Leave row and enter preview via hostingView.mouseEntered -> stays open past 240ms.
        controller.hover(index: 0, isHovering: false)
        let enterEvent = try #require(NSEvent.enterExitEvent(
            with: .mouseEntered,
            location: .zero,
            modifierFlags: [],
            timestamp: 0,
            windowNumber: hosting.window?.windowNumber ?? 0,
            context: nil,
            eventNumber: 0,
            trackingNumber: 0,
            userData: nil
        ))
        hosting.mouseEntered(with: enterEvent)
        harness.scheduler.advance(by: .milliseconds(350))
        #expect(controller.isPreviewShown)

        // Leave preview via hostingView.mouseExited -> closes after 240ms and clears NSTextView storage.
        let exitEvent = try #require(NSEvent.enterExitEvent(
            with: .mouseExited,
            location: .zero,
            modifierFlags: [],
            timestamp: 0,
            windowNumber: hosting.window?.windowNumber ?? 0,
            context: nil,
            eventNumber: 0,
            trackingNumber: 0,
            userData: nil
        ))
        hosting.mouseExited(with: exitEvent)
        harness.scheduler.advance(by: .milliseconds(220))
        #expect(controller.isPreviewShown)
        harness.scheduler.advance(by: .milliseconds(25))
        #expect(!controller.isPreviewShown)
        #expect(controller.previewText == nil)
        #expect(controller.previewImage == nil)
        #expect(!controller.previewIsTruncated)
        #expect(controller.previewFailureText == nil)
        #expect(!controller.previewIsLoading)
        #expect(textView.string.isEmpty)
    }

    @Test("File Clip metadata inspection reports existing files, directories, and missing items in order without reading content")
    func fileClipMetadataPreviewAndPanelRestrictions() throws {
        let root = try TestFixtures.makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(at: root) }

        let fileURL = root.appendingPathComponent("note.txt")
        let folderURL = root.appendingPathComponent("Subdir", isDirectory: true)
        let missingURL = root.appendingPathComponent("deleted.pdf")
        try Data("hello world".utf8).write(to: fileURL)
        try FileManager.default.createDirectory(at: folderURL, withIntermediateDirectories: true)

        let entries = PreviewPopoverController.inspectFileMetadata(paths: [
            fileURL.path,
            folderURL.path,
            missingURL.path,
        ])
        #expect(entries.count == 3)
        #expect(entries[0] == FilePreviewEntry(
            path: fileURL.path,
            name: "note.txt",
            byteSize: 11,
            isDirectory: false,
            exists: true
        ))
        #expect(entries[1] == FilePreviewEntry(
            path: folderURL.path,
            name: "Subdir",
            byteSize: nil,
            isDirectory: true,
            exists: true
        ))
        #expect(entries[2] == FilePreviewEntry(
            path: missingURL.path,
            name: "deleted.pdf",
            byteSize: nil,
            isDirectory: false,
            exists: false
        ))

        // Panel state disables Cmd+P and Cmd+S on File Clips while preserving Enter, Option+Enter, Space, and Delete.
        let fileClip = TestFixtures.clip(
            1,
            kind: .file,
            preview: "note.txt 等 3 个文件",
            fileCount: 3,
            firstFilePath: fileURL.path
        )
        let state = PanelNavigationState()
        state.apply(overview: TestFixtures.overview(visible: [fileClip]))

        let pinEffects = state.handle(.commandP)
        #expect(pinEffects == [.togglePin(relativePath: fileClip.relativePath)])

        let snippetEffects = state.handle(.commandS)
        #expect(snippetEffects == [.showNotice("文件条目仅存本机，不支持转存为片段")])
        #expect(state.pendingSnippetSave == nil)

        let previewEffects = state.handle(.space)
        #expect(previewEffects == [.preview(.clip(relativePath: fileClip.relativePath))])

        let pasteEffects = state.handle(.enter)
        #expect(pasteEffects == [.paste(.clip(relativePath: fileClip.relativePath), clipboardOnly: false)])

        let optionPasteEffects = state.handle(.optionEnter)
        #expect(optionPasteEffects == [.paste(.clip(relativePath: fileClip.relativePath), clipboardOnly: true)])
    }

    @Test("FloatingPanelController hides disabled Snippet Groups and Snippets and keeps enabled counts while Store retains all for management")
    func disabledSnippetsHiddenInPanelButRetainedInStore() throws {
        let (harness, _) = try makeHarness()
        defer { harness.cleanUp() }

        let mixed = try harness.store.createSnippetGroup(
            CreateSnippetGroupRequest(name: "Mixed", order: 1, enabled: true)
        )
        let active = try harness.store.createSnippet(
            CreateSnippetRequest(groupId: mixed.id, title: "Active", body: "active", order: 1, enabled: true)
        )
        let disabled = try harness.store.createSnippet(
            CreateSnippetRequest(groupId: mixed.id, title: "Disabled", body: "disabled", order: 2, enabled: false)
        )
        let disabledGroup = try harness.store.createSnippetGroup(
            CreateSnippetGroupRequest(name: "HiddenGroup", order: 2, enabled: false)
        )
        _ = try harness.store.createSnippet(
            CreateSnippetRequest(groupId: disabledGroup.id, title: "Child", body: "child", order: 1, enabled: true)
        )

        harness.store.refresh()
        harness.controller.syncStore()

        // Management properties on FoldclipStore keep every group and snippet.
        #expect(harness.store.snippetGroups.count == 2)
        #expect(harness.store.snippets.count == 3)

        // Panel-facing enabled properties hide disabled items and groups.
        #expect(harness.store.enabledSnippetGroups.map(\.id) == [mixed.id])
        #expect(harness.store.enabledSnippetGroups.first?.snippetCount == 1)
        #expect(harness.store.enabledSnippetSummaries.map(\.relativePath) == [active.summary.relativePath])
        #expect(!harness.store.enabledSnippetSummaries.contains(where: { $0.relativePath == disabled.summary.relativePath }))

        harness.state.prepareForDisplay(mode: .snippets)
        #expect(harness.state.rows.map(\.id) == ["snippetGroup:\(mixed.id)"])

        _ = harness.state.handle(.right)
        #expect(harness.state.flyoutRows.compactMap(\.snippet?.relativePath) == [active.summary.relativePath])
    }

    @Test("ToastController generation guard prevents a stale fade-out completion from hiding a newly shown toast")
    func toastGenerationGuardPreventsStaleDismiss() {
        var pendingCompletions: [@MainActor @Sendable () -> Void] = []
        let toast = ToastController { _, _, completion in
            pendingCompletions.append(completion)
        }

        toast.show("第一条提示", anchor: nil, mouseLocation: nil, screens: [])
        #expect(toast.isVisible)
        toast.dismiss()
        #expect(pendingCompletions.count == 1)

        // Show a second toast before the first fade-out finishes.
        toast.show("第二条提示", anchor: nil, mouseLocation: nil, screens: [])
        #expect(toast.isVisible)

        // Firing the stale completion must not orderOut the second toast.
        pendingCompletions[0]()
        #expect(toast.isVisible)

        // Dismissing the second toast and running its completion hides it.
        toast.dismiss()
        #expect(pendingCompletions.count == 2)
        pendingCompletions[1]()
        #expect(!toast.isVisible)
    }
}
