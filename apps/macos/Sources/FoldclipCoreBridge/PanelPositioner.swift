import AppKit
import ApplicationServices
import Foundation

/// One display: the full frame and the area not covered by the menu bar or Dock.
public struct PanelScreen: Equatable, Hashable, Sendable {
    public var frame: CGRect
    public var visibleFrame: CGRect

    public init(frame: CGRect, visibleFrame: CGRect) {
        self.frame = frame
        self.visibleFrame = visibleFrame
    }

    /// Screen containing `point` (any part of the frame, even under the menu bar), else `nil`.
    public func contains(_ point: CGPoint) -> Bool {
        frame.contains(point)
    }
}

/// Which horizontal edge of the main panel a flyout or preview sits on.
public enum HorizontalSide: Equatable, Hashable, Sendable {
    case left
    case right
}

/// Computed screen frame and resolved horizontal side for a group flyout panel.
public struct FlyoutPlacement: Equatable, Hashable, Sendable {
    public let frame: CGRect
    public let side: HorizontalSide

    public init(frame: CGRect, side: HorizontalSide) {
        self.frame = frame
        self.side = side
    }
}

/// Pure placement math for the floating panel. Every rect is in AppKit screen coordinates
/// (origin at the bottom-left of the main display).
public enum PanelPositioner {
    /// Gap between the panel and the caret / pointer / menu bar.
    public static let defaultGap: CGFloat = 8
    /// Compact gap between the main floating panel and a group flyout panel.
    public static let flyoutGap: CGFloat = 5

    /// Frame for a panel of `size`.
    ///
    /// - `mode`: `.followCursor` places the panel under the text caret (`textCursor`), or
    ///   under the pointer when the caret is unknown (no Accessibility permission, no text
    ///   focus); the other modes anchor on the display that contains the caret or pointer.
    /// - `screens`: in `NSScreen.screens` order; the first entry is the main display.
    public static func panelFrame(
        size: CGSize,
        mode: PanelPositionMode,
        textCursor: CGRect?,
        mouseLocation: CGPoint?,
        screens: [PanelScreen],
        lastOrigin: CGPoint? = nil,
        gap: CGFloat = defaultGap
    ) -> CGRect {
        let fallbackScreen = PanelScreen(frame: CGRect(origin: .zero, size: size), visibleFrame: CGRect(origin: .zero, size: size))
        if mode == .rememberLastPosition, let saved = lastOrigin, saved.x.isFinite, saved.y.isFinite {
            let proposed = CGRect(origin: saved, size: size)
            let targetScreen = screen(forFrame: proposed, in: screens) ?? fallbackScreen
            return clamp(proposed, to: targetScreen.visibleFrame)
        }

        let screen = screen(for: textCursor, mouseLocation: mouseLocation, in: screens) ?? screens.first ?? fallbackScreen
        let mouse = mouseLocation ?? CGPoint(x: screen.visibleFrame.midX, y: screen.visibleFrame.midY)

        let proposed: CGRect
        switch mode {
        case .screenCenter, .rememberLastPosition:
            proposed = CGRect(
                x: screen.visibleFrame.midX - size.width / 2,
                y: screen.visibleFrame.midY - size.height / 2,
                width: size.width,
                height: size.height
            )
        case .belowMenuBar:
            proposed = CGRect(
                x: screen.visibleFrame.midX - size.width / 2,
                y: screen.visibleFrame.maxY - gap - size.height,
                width: size.width,
                height: size.height
            )
        case .followCursor:
            proposed = frameNearPointer(size: size, textCursor: textCursor, mouse: mouse, visible: screen.visibleFrame, gap: gap)
        }
        return clamp(proposed, to: screen.visibleFrame)
    }

    /// Side preview placement: right of `anchor`, flipped left when space is insufficient,
    /// top-aligned, and clamped to the display containing `anchor`.
    public static func previewFrame(
        size: CGSize,
        beside anchor: CGRect,
        screens: [PanelScreen],
        gap: CGFloat = defaultGap
    ) -> CGRect {
        let targetScreen = screen(forFrame: anchor, in: screens) ?? screens.first
        let visible = targetScreen?.visibleFrame ?? CGRect(x: 0, y: 0, width: 1440, height: 900)
        let y = anchor.maxY - size.height
        let right = CGRect(x: anchor.maxX + gap, y: y, width: size.width, height: size.height)
        let left = CGRect(x: anchor.minX - gap - size.width, y: y, width: size.width, height: size.height)

        let proposed: CGRect
        if right.maxX <= visible.maxX {
            proposed = right
        } else if left.minX >= visible.minX {
            proposed = left
        } else {
            let rightRoom = visible.maxX - (anchor.maxX + gap)
            let leftRoom = (anchor.minX - gap) - visible.minX
            proposed = rightRoom >= leftRoom ? right : left
        }
        return clamp(proposed, to: visible)
    }

    /// Group flyout placement: right of `mainPanelFrame` by default, flipped left when space
    /// on the right is insufficient, top-aligned to `anchorRowRect.maxY`, height-capped and
    /// clamped to the display containing `mainPanelFrame`.
    public static func flyoutPlacement(
        preferredSize: CGSize,
        anchorRowRect: CGRect,
        beside mainPanelFrame: CGRect,
        screens: [PanelScreen],
        gap: CGFloat = flyoutGap
    ) -> FlyoutPlacement {
        let targetScreen = screen(forFrame: mainPanelFrame, in: screens) ?? screens.first
        let visible = targetScreen?.visibleFrame ?? CGRect(x: 0, y: 0, width: 1440, height: 900)
        let height = min(preferredSize.height, visible.height)
        let width = preferredSize.width
        let y = anchorRowRect.maxY - height
        let rightX = mainPanelFrame.maxX + gap
        let leftX = mainPanelFrame.minX - gap - width
        let right = CGRect(x: rightX, y: y, width: width, height: height)
        let left = CGRect(x: leftX, y: y, width: width, height: height)

        let side: HorizontalSide
        let proposed: CGRect
        if right.maxX <= visible.maxX {
            side = .right
            proposed = right
        } else if left.minX >= visible.minX {
            side = .left
            proposed = left
        } else {
            let rightRoom = visible.maxX - rightX
            let leftRoom = (mainPanelFrame.minX - gap) - visible.minX
            if rightRoom >= leftRoom {
                side = .right
                proposed = right
            } else {
                side = .left
                proposed = left
            }
        }
        return FlyoutPlacement(frame: clamp(proposed, to: visible), side: side)
    }

    /// Side preview placement when a group flyout is open: prefers the opposite side of
    /// `mainPanel` from `flyout.side`, falls back to the outer side of `flyout`, and clamps
    /// to the display containing `mainPanel`.
    public static func previewFrame(
        size: CGSize,
        beside mainPanel: CGRect,
        flyout: FlyoutPlacement,
        screens: [PanelScreen],
        gap: CGFloat = defaultGap
    ) -> CGRect {
        let targetScreen = screen(forFrame: mainPanel, in: screens) ?? screens.first
        let visible = targetScreen?.visibleFrame ?? CGRect(x: 0, y: 0, width: 1440, height: 900)
        let y = mainPanel.maxY - size.height

        let opposite: CGRect
        let oppositeFits: Bool
        let oppositeRoom: CGFloat
        let outer: CGRect
        let outerFits: Bool
        let outerRoom: CGFloat

        switch flyout.side {
        case .right:
            opposite = CGRect(x: mainPanel.minX - gap - size.width, y: y, width: size.width, height: size.height)
            oppositeFits = opposite.minX >= visible.minX
            oppositeRoom = (mainPanel.minX - gap) - visible.minX

            outer = CGRect(x: flyout.frame.maxX + gap, y: y, width: size.width, height: size.height)
            outerFits = outer.maxX <= visible.maxX
            outerRoom = visible.maxX - (flyout.frame.maxX + gap)
        case .left:
            opposite = CGRect(x: mainPanel.maxX + gap, y: y, width: size.width, height: size.height)
            oppositeFits = opposite.maxX <= visible.maxX
            oppositeRoom = visible.maxX - (mainPanel.maxX + gap)

            outer = CGRect(x: flyout.frame.minX - gap - size.width, y: y, width: size.width, height: size.height)
            outerFits = outer.minX >= visible.minX
            outerRoom = (flyout.frame.minX - gap) - visible.minX
        }

        let proposed: CGRect
        if oppositeFits {
            proposed = opposite
        } else if outerFits {
            proposed = outer
        } else {
            proposed = oppositeRoom >= outerRoom ? opposite : outer
        }
        return clamp(proposed, to: visible)
    }

    /// Below the caret (or the pointer), flipped above it when the space underneath is
    /// too small, otherwise on the side with more room.
    static func frameNearPointer(size: CGSize, textCursor: CGRect?, mouse: CGPoint, visible: CGRect, gap: CGFloat) -> CGRect {
        if let cursor = textCursor {
            let x = cursor.midX - size.width / 2
            let below = CGRect(x: x, y: cursor.minY - gap - size.height, width: size.width, height: size.height)
            if below.minY >= visible.minY {
                return below
            }
            let above = CGRect(x: x, y: cursor.maxY + gap, width: size.width, height: size.height)
            if above.maxY <= visible.maxY {
                return above
            }
            let roomBelow = cursor.minY - visible.minY
            let roomAbove = visible.maxY - cursor.maxY
            return roomBelow >= roomAbove ? below : above
        }
        let x = mouse.x - size.width / 2
        let below = CGRect(x: x, y: mouse.y - gap - size.height, width: size.width, height: size.height)
        if below.minY >= visible.minY {
            return below
        }
        return CGRect(x: x, y: mouse.y + gap, width: size.width, height: size.height)
    }

    /// Keeps the panel inside `visible`; a panel larger than `visible` starts at its origin.
    public static func clamp(_ frame: CGRect, to visible: CGRect) -> CGRect {
        var x = frame.minX
        var y = frame.minY
        if frame.width >= visible.width {
            x = visible.minX
        } else {
            x = min(max(x, visible.minX), visible.maxX - frame.width)
        }
        if frame.height >= visible.height {
            y = visible.minY
        } else {
            y = min(max(y, visible.minY), visible.maxY - frame.height)
        }
        return CGRect(x: x, y: y, width: frame.width, height: frame.height)
    }

    /// Display holding the caret, else the pointer, else the main display.
    static func screen(for textCursor: CGRect?, mouseLocation: CGPoint?, in screens: [PanelScreen]) -> PanelScreen? {
        if let cursor = textCursor, !cursor.isNull {
            if let screen = screens.first(where: { $0.contains(CGPoint(x: cursor.midX, y: cursor.midY)) }) {
                return screen
            }
        }
        if let mouse = mouseLocation, let screen = screens.first(where: { $0.contains(mouse) }) {
            return screen
        }
        return screens.first
    }

    /// Display overlapping `frame` the most, or the nearest display when `frame` is off every screen.
    static func screen(forFrame frame: CGRect, in screens: [PanelScreen]) -> PanelScreen? {
        guard !screens.isEmpty else { return nil }
        var bestIntersecting: PanelScreen?
        var bestArea: CGFloat = 0
        for candidate in screens {
            let intersection = candidate.frame.intersection(frame)
            guard !intersection.isNull, intersection.width > 0, intersection.height > 0 else { continue }
            let area = intersection.width * intersection.height
            if area > bestArea {
                bestArea = area
                bestIntersecting = candidate
            }
        }
        if let bestIntersecting {
            return bestIntersecting
        }

        let center = CGPoint(x: frame.midX, y: frame.midY)
        return screens.min { lhs, rhs in
            squaredDistance(from: center, to: lhs.visibleFrame) < squaredDistance(from: center, to: rhs.visibleFrame)
        }
    }

    private static func squaredDistance(from point: CGPoint, to rect: CGRect) -> CGFloat {
        let clampedX = min(max(point.x, rect.minX), rect.maxX)
        let clampedY = min(max(point.y, rect.minY), rect.maxY)
        let dx = point.x - clampedX
        let dy = point.y - clampedY
        return dx * dx + dy * dy
    }
}

// MARK: - System adapters

public protocol PanelScreenProviding {
    var panelScreens: [PanelScreen] { get }
}

public struct NSScreenProvider: PanelScreenProviding {
    public init() {}

    public var panelScreens: [PanelScreen] {
        NSScreen.screens.map { PanelScreen(frame: $0.frame, visibleFrame: $0.visibleFrame) }
    }
}

public protocol MouseLocationProviding {
    /// Pointer position in screen coordinates, even when the app is not active.
    var mouseLocation: CGPoint { get }
}

public struct EventMouseLocationProvider: MouseLocationProviding {
    public init() {}

    public var mouseLocation: CGPoint {
        NSEvent.mouseLocation
    }
}

/// Locates the text caret of the frontmost application.
public protocol TextCursorLocating {
    /// Caret bounds in AppKit screen coordinates; `nil` when unknown.
    func textCursorRect() -> CGRect?
}

/// Reads the caret through the Accessibility API
/// (`kAXSelectedTextRangeAttribute` → `kAXBoundsForRangeParameterizedAttribute`).
/// Returns `nil` without Accessibility permission or when the focused element has no caret.
public final class AccessibilityTextCursorLocator: TextCursorLocating {
    /// AX calls are bounded so a hung target application cannot stall the panel.
    public var messagingTimeout: Float = 0.25

    public init() {}

    public func textCursorRect() -> CGRect? {
        guard AXIsProcessTrusted() else { return nil }
        let systemWide = AXUIElementCreateSystemWide()
        AXUIElementSetMessagingTimeout(systemWide, messagingTimeout)
        var focused: CFTypeRef?
        guard AXUIElementCopyAttributeValue(systemWide, kAXFocusedUIElementAttribute as CFString, &focused) == .success,
              let element = focused,
              CFGetTypeID(element) == AXUIElementGetTypeID()
        else {
            return nil
        }
        let uiElement = element as! AXUIElement
        AXUIElementSetMessagingTimeout(uiElement, messagingTimeout)
        var rangeValue: CFTypeRef?
        guard AXUIElementCopyAttributeValue(uiElement, kAXSelectedTextRangeAttribute as CFString, &rangeValue) == .success,
              let range = rangeValue
        else {
            return nil
        }
        var boundsValue: CFTypeRef?
        guard AXUIElementCopyParameterizedAttributeValue(
            uiElement, kAXBoundsForRangeParameterizedAttribute as CFString, range, &boundsValue
        ) == .success,
              let bounds = boundsValue,
              CFGetTypeID(bounds) == AXValueGetTypeID()
        else {
            return nil
        }
        var rect = CGRect.zero
        guard AXValueGetValue(bounds as! AXValue, .cgRect, &rect) else { return nil }
        return Self.appKitRect(fromAccessibility: rect, primaryTop: NSScreen.screens.first?.frame.maxY ?? 0)
    }

    /// Accessibility uses a top-left origin on the main display; AppKit uses a bottom-left one.
    static func appKitRect(fromAccessibility rect: CGRect, primaryTop: CGFloat) -> CGRect {
        CGRect(x: rect.minX, y: primaryTop - rect.maxY, width: rect.width, height: rect.height)
    }
}
