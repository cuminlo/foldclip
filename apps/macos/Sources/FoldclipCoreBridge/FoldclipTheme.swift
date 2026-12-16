import AppKit
import SwiftUI

/// Lightweight compile-time design tokens and native SwiftUI modifiers shared across the
/// Snippet Manager, Settings, and Floating Panel windows.
public enum FoldclipTheme {
    public enum Radius {
        public static let panel: CGFloat = 12
        public static let card: CGFloat = 10
        public static let control: CGFloat = 8
        public static let row: CGFloat = 6
        public static let keycap: CGFloat = 5

        public static func inner(outer: CGFloat, padding: CGFloat) -> CGFloat {
            max(0, outer - padding)
        }
    }

    public enum Spacing {
        public static let xs: CGFloat = 4
        public static let sm: CGFloat = 8
        public static let md: CGFloat = 12
        public static let lg: CGFloat = 16
        public static let xl: CGFloat = 20
    }

    public enum Border {
        public static let darkAlpha: CGFloat = 0.14
        public static let lightAlpha: CGFloat = 0.10

        public static func adaptiveStrokeColor(for colorScheme: ColorScheme) -> Color {
            colorScheme == .dark ? Color.white.opacity(darkAlpha) : Color.black.opacity(lightAlpha)
        }

        public static func adaptiveStrokeCGColor(isDark: Bool) -> CGColor {
            isDark
                ? NSColor(white: 1.0, alpha: darkAlpha).cgColor
                : NSColor(white: 0.0, alpha: lightAlpha).cgColor
        }

        public static func onePixel(for displayScale: CGFloat) -> CGFloat {
            1.0 / max(displayScale, 1.0)
        }
    }
}

public struct AdaptiveOutlineModifier: ViewModifier {
    private let cornerRadius: CGFloat
    private let clipsToShape: Bool
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.displayScale) private var displayScale

    public init(cornerRadius: CGFloat, clipsToShape: Bool) {
        self.cornerRadius = cornerRadius
        self.clipsToShape = clipsToShape
    }

    public func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
        let stroke = shape.strokeBorder(
            FoldclipTheme.Border.adaptiveStrokeColor(for: colorScheme),
            lineWidth: FoldclipTheme.Border.onePixel(for: displayScale)
        )
        if clipsToShape {
            content.clipShape(shape).overlay(stroke)
        } else {
            content.overlay(stroke)
        }
    }
}

public extension View {
    func adaptiveImageOutline(cornerRadius: CGFloat = FoldclipTheme.Radius.row) -> some View {
        modifier(AdaptiveOutlineModifier(cornerRadius: cornerRadius, clipsToShape: true))
    }

    func adaptiveSurfaceOutline(cornerRadius: CGFloat = FoldclipTheme.Radius.panel) -> some View {
        modifier(AdaptiveOutlineModifier(cornerRadius: cornerRadius, clipsToShape: false))
    }
}

/// Compact native keycap badge used for shortcut display and inline key hints.
public struct KeycapBadge: View {
    public enum Size: Sendable {
        case compact
        case regular

        var fontSize: CGFloat {
            switch self {
            case .compact: 11
            case .regular: 12
            }
        }

        var horizontalPadding: CGFloat {
            switch self {
            case .compact: 6
            case .regular: 10
            }
        }

        var verticalPadding: CGFloat {
            switch self {
            case .compact: 2
            case .regular: 4
            }
        }
    }

    private let text: String
    private let isHighlighted: Bool
    private let minWidth: CGFloat?
    private let size: Size

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.displayScale) private var displayScale

    public init(
        _ text: String,
        isHighlighted: Bool = false,
        minWidth: CGFloat? = nil,
        size: Size = .compact
    ) {
        self.text = text
        self.isHighlighted = isHighlighted
        self.minWidth = minWidth
        self.size = size
    }

    public var body: some View {
        let shape = RoundedRectangle(cornerRadius: FoldclipTheme.Radius.keycap, style: .continuous)
        Text(text)
            .font(.system(size: size.fontSize, weight: .medium))
            .monospacedDigit()
            .foregroundStyle(isHighlighted ? Color.accentColor : .secondary)
            .padding(.horizontal, size.horizontalPadding)
            .padding(.vertical, size.verticalPadding)
            .frame(minWidth: minWidth)
            .background(
                shape.fill(isHighlighted ? Color.accentColor.opacity(0.12) : Color.primary.opacity(0.06))
            )
            .overlay(
                shape.strokeBorder(
                    isHighlighted ? Color.accentColor : FoldclipTheme.Border.adaptiveStrokeColor(for: colorScheme),
                    lineWidth: FoldclipTheme.Border.onePixel(for: displayScale)
                )
            )
    }
}
