import CoreGraphics
import Foundation
import Testing
import FoldclipCoreBridge

@Suite("PanelPositioner")
struct PanelPositionerTests {
    private let panel = CGSize(width: 520, height: 400)
    private let gap = PanelPositioner.defaultGap

    /// Main laptop display plus a taller external display to its right, overlapping vertically.
    private var screens: [PanelScreen] {
        [
            PanelScreen(frame: CGRect(x: 0, y: 0, width: 1440, height: 900), visibleFrame: CGRect(x: 0, y: 25, width: 1440, height: 875)),
            PanelScreen(frame: CGRect(x: 1440, y: -200, width: 1920, height: 1080), visibleFrame: CGRect(x: 1440, y: -195, width: 1920, height: 1075)),
        ]
    }

    private func frame(_ mode: PanelPositionMode, cursor: CGRect? = nil, mouse: CGPoint? = nil) -> CGRect {
        PanelPositioner.panelFrame(size: panel, mode: mode, textCursor: cursor, mouseLocation: mouse, screens: screens)
    }

    @Test("screenCenter centers on the display holding the pointer, else the main display")
    func screenCenter() {
        let main = frame(.screenCenter)
        #expect(main.origin == CGPoint(x: 460, y: 262.5))
        #expect(main.size == panel)

        let external = frame(.screenCenter, mouse: CGPoint(x: 2000, y: 500))
        #expect(external.origin == CGPoint(x: 2140, y: 142.5))
    }

    @Test("belowMenuBar hangs the panel from the top of the visible area of that display")
    func belowMenuBar() {
        let main = frame(.belowMenuBar)
        #expect(main.origin == CGPoint(x: 460, y: 900 - gap - 400))

        let external = frame(.belowMenuBar, mouse: CGPoint(x: 3000, y: -100))
        #expect(external.origin == CGPoint(x: 2140, y: 880 - gap - 400))
    }

    @Test("followCursor puts the panel under the text caret on its display")
    func followCaret() {
        let result = frame(.followCursor, cursor: CGRect(x: 700, y: 600, width: 8, height: 16), mouse: CGPoint(x: 2000, y: 500))

        // The caret, not the pointer, picks the display.
        #expect(result.origin == CGPoint(x: 704 - 260, y: 600 - gap - 400))
        #expect(screens[0].visibleFrame.contains(result))
    }

    @Test("followCursor falls back to the pointer when the caret is unavailable and flips above near the bottom")
    func followPointerFallback() {
        let nearBottom = frame(.followCursor, mouse: CGPoint(x: 100, y: 100))
        #expect(nearBottom.origin == CGPoint(x: 0, y: 100 + gap))

        let roomy = frame(.followCursor, mouse: CGPoint(x: 720, y: 700))
        #expect(roomy.origin == CGPoint(x: 720 - 260, y: 700 - gap - 400))
    }

    @Test("followCursor without caret or pointer uses the centre of the main display")
    func followNothingAvailable() {
        let result = frame(.followCursor)

        #expect(result.origin == CGPoint(x: 460, y: 462.5 - gap - 400))
        #expect(result.maxY <= 900)
    }

    @Test("A caret outside every display falls back to the pointer, then to the main display")
    func offscreenCaret() {
        let viaPointer = frame(.screenCenter, cursor: CGRect(x: -5000, y: -5000, width: 1, height: 1), mouse: CGPoint(x: 1500, y: 0))
        #expect(viaPointer.origin == CGPoint(x: 2140, y: 142.5))

        let viaMain = frame(.screenCenter, cursor: CGRect(x: -5000, y: -5000, width: 1, height: 1))
        #expect(viaMain.origin == CGPoint(x: 460, y: 262.5))
    }

    @Test("The panel is clamped to the visible frame of its display, menu bar and Dock excluded")
    func clamping() {
        let atLeftEdge = frame(.followCursor, cursor: CGRect(x: 10, y: 600, width: 2, height: 14))
        #expect(atLeftEdge.minX == 0)
        #expect(atLeftEdge.minY == 600 - gap - 400)

        let externalTop = frame(.followCursor, cursor: CGRect(x: 3300, y: 860, width: 2, height: 14))
        #expect(externalTop.maxX <= 3360)
        #expect(externalTop.maxY <= 880)
    }

    @Test("clamp pins an oversized panel to the origin and leaves fitting frames alone")
    func clampFunction() {
        let visible = CGRect(x: 1440, y: -195, width: 1920, height: 1075)

        let oversized = PanelPositioner.clamp(CGRect(x: 1600, y: 0, width: 2000, height: 1200), to: visible)
        #expect(oversized.origin == visible.origin)

        let fitting = PanelPositioner.clamp(CGRect(x: 1500, y: 0, width: 100, height: 100), to: visible)
        #expect(fitting == CGRect(x: 1500, y: 0, width: 100, height: 100))

        let shifted = PanelPositioner.clamp(CGRect(x: 3300, y: 900, width: 100, height: 100), to: visible)
        #expect(shifted == CGRect(x: 3260, y: 780, width: 100, height: 100))
    }

    @Test("With no display information the panel still gets a usable frame")
    func noScreens() {
        let result = PanelPositioner.panelFrame(size: panel, mode: .screenCenter, textCursor: nil, mouseLocation: nil, screens: [])

        #expect(result == CGRect(origin: .zero, size: panel))
    }

    @Test("PanelScreen.contains covers the whole frame, visible or not")
    func screenContains() {
        let screen = PanelScreen(frame: CGRect(x: 1440, y: -200, width: 1920, height: 1080), visibleFrame: CGRect(x: 1440, y: -195, width: 1920, height: 1075))

        #expect(screen.contains(CGPoint(x: 1440, y: -200)))
        #expect(screen.contains(CGPoint(x: 3359, y: 879)))
        #expect(!screen.contains(CGPoint(x: 1439, y: 0)))
        #expect(!screen.contains(CGPoint(x: 3360, y: 0)))
    }

    @Test("rememberLastPosition restores saved coordinates, falls back to center when missing, and clamps across display changes")
    func rememberLastPosition() {
        let mainSaved = CGPoint(x: 180, y: 310)
        let restoredMain = PanelPositioner.panelFrame(
            size: panel,
            mode: .rememberLastPosition,
            textCursor: nil,
            mouseLocation: CGPoint(x: 2000, y: 500),
            screens: screens,
            lastOrigin: mainSaved
        )
        #expect(restoredMain == CGRect(origin: mainSaved, size: panel))

        // Saved coordinate on the external display stays there even if the pointer is on the main display.
        let externalSaved = CGPoint(x: 2300, y: 200)
        let restoredExternal = PanelPositioner.panelFrame(
            size: panel,
            mode: .rememberLastPosition,
            textCursor: nil,
            mouseLocation: CGPoint(x: 200, y: 200),
            screens: screens,
            lastOrigin: externalSaved
        )
        #expect(restoredExternal == CGRect(origin: externalSaved, size: panel))

        // Without saved origin (or with non-finite coordinates), fall back to screen center on the active display.
        let fallbackNoOrigin = PanelPositioner.panelFrame(
            size: panel,
            mode: .rememberLastPosition,
            textCursor: nil,
            mouseLocation: CGPoint(x: 2000, y: 500),
            screens: screens,
            lastOrigin: nil
        )
        #expect(fallbackNoOrigin.origin == CGPoint(x: 2140, y: 142.5))

        let fallbackNaN = PanelPositioner.panelFrame(
            size: panel,
            mode: .rememberLastPosition,
            textCursor: nil,
            mouseLocation: nil,
            screens: screens,
            lastOrigin: CGPoint(x: CGFloat.nan, y: 100)
        )
        #expect(fallbackNaN.origin == CGPoint(x: 460, y: 262.5))

        // Overlapping Dock / menu bar on main display is clamped into visibleFrame.
        let dockOverlap = PanelPositioner.panelFrame(
            size: panel,
            mode: .rememberLastPosition,
            textCursor: nil,
            mouseLocation: nil,
            screens: screens,
            lastOrigin: CGPoint(x: 100, y: 0)
        )
        #expect(dockOverlap == CGRect(x: 100, y: 25, width: panel.width, height: panel.height))

        // External display disconnected: only main display remains, so external coordinates clamp into main visibleFrame.
        let disconnected = PanelPositioner.panelFrame(
            size: panel,
            mode: .rememberLastPosition,
            textCursor: nil,
            mouseLocation: nil,
            screens: [screens[0]],
            lastOrigin: externalSaved
        )
        #expect(screens[0].visibleFrame.contains(disconnected))
        #expect(disconnected == CGRect(x: 1440 - panel.width, y: 200, width: panel.width, height: panel.height))

        // Extreme off-screen negative origin clamps cleanly back inside visibleFrame.
        let extremeNegative = PanelPositioner.panelFrame(
            size: panel,
            mode: .rememberLastPosition,
            textCursor: nil,
            mouseLocation: nil,
            screens: [screens[0]],
            lastOrigin: CGPoint(x: -5000, y: -3000)
        )
        #expect(extremeNegative == CGRect(x: 0, y: 25, width: panel.width, height: panel.height))
    }

    @Test("previewFrame places on the right when room permits, flips left near right edge, and clamps vertically")
    func previewFramePlacement() {
        let previewSize = CGSize(width: 340, height: 480)
        let anchorSize = CGSize(width: 420, height: 480)

        // Roomy right side on main display.
        let leftAnchor = CGRect(origin: CGPoint(x: 200, y: 200), size: anchorSize)
        let rightPlaced = PanelPositioner.previewFrame(size: previewSize, beside: leftAnchor, screens: screens)
        #expect(rightPlaced == CGRect(x: 620 + gap, y: 200, width: 340, height: 480))

        // Near right edge of main display: flips to left side.
        let rightEdgeAnchor = CGRect(origin: CGPoint(x: 980, y: 200), size: anchorSize)
        let flippedLeft = PanelPositioner.previewFrame(size: previewSize, beside: rightEdgeAnchor, screens: screens)
        #expect(flippedLeft == CGRect(x: 980 - gap - 340, y: 200, width: 340, height: 480))

        // Near top and bottom on external display: flips at external right edge and clamps vertically.
        let externalNearRightTop = CGRect(origin: CGPoint(x: 2900, y: 450), size: anchorSize)
        let externalPreview = PanelPositioner.previewFrame(size: previewSize, beside: externalNearRightTop, screens: screens)
        #expect(externalPreview.maxY == screens[1].visibleFrame.maxY)
        #expect(externalPreview.minX == 2900 - gap - 340)
        #expect(screens[1].visibleFrame.contains(externalPreview))

        // Narrow screen where neither side fits fully: chooses the side with more horizontal room and clamps.
        let narrowScreen = PanelScreen(frame: CGRect(x: 0, y: 0, width: 700, height: 600), visibleFrame: CGRect(x: 0, y: 0, width: 700, height: 600))
        let narrowAnchor = CGRect(origin: CGPoint(x: 100, y: 50), size: anchorSize)
        // Left room = 100 - 8 = 92; Right room = 700 - (520 + 8) = 172 -> picks right and clamps to 700 - 340 = 360.
        let narrowPreview = PanelPositioner.previewFrame(size: previewSize, beside: narrowAnchor, screens: [narrowScreen])
        #expect(narrowPreview == CGRect(x: 360, y: 50, width: 340, height: 480))
    }
}
