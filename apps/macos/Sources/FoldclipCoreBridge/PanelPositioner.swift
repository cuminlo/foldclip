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

/// Pure placement math for the floating panel. Every rect is in AppKit screen coordinates
/// (origin at the bottom-left of the main display).
public enum PanelPositioner {
    /// Gap between the panel and the caret / pointer / menu bar.
    public static let defaultGap: CGFloat = 8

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
        gap: CGFloat = defaultGap
    ) -> CGRect {
        let fallbackScreen = PanelScreen(frame: CGRect(origin: .zero, size: size), visibleFrame: CGRect(origin: .zero, size: size))
        let screen = screen(for: textCursor, mouseLocation: mouseLocation, in: screens) ?? screens.first ?? fallbackScreen
        let mouse = mouseLocation ?? CGPoint(x: screen.visibleFrame.midX, y: screen.visibleFrame.midY)

        let proposed: CGRect
        switch mode {
        case .screenCenter:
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
