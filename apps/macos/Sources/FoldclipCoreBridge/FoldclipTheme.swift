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
        public static func adaptiveStrokeColor(for colorScheme: ColorScheme) -> Color {
            colorScheme == .dark ? Color.white.opacity(0.14) : Color.black.opacity(0.10)
        }

        public static func onePixel(for displayScale: CGFloat) -> CGFloat {
            1.0 / max(displayScale, 1.0)
        }
    }
}

public struct AdaptiveImageOutlineModifier: ViewModifier {
    private let cornerRadius: CGFloat
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.displayScale) private var displayScale

    public init(cornerRadius: CGFloat = FoldclipTheme.Radius.row) {
        self.cornerRadius = cornerRadius
    }

    public func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
        content
            .clipShape(shape)
            .overlay(
                shape.strokeBorder(
                    FoldclipTheme.Border.adaptiveStrokeColor(for: colorScheme),
                    lineWidth: FoldclipTheme.Border.onePixel(for: displayScale)
                )
            )
    }
}

public struct AdaptiveSurfaceOutlineModifier: ViewModifier {
    private let cornerRadius: CGFloat
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.displayScale) private var displayScale

    public init(cornerRadius: CGFloat = FoldclipTheme.Radius.panel) {
        self.cornerRadius = cornerRadius
    }

    public func body(content: Content) -> some View {
        content
            .overlay(
                RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
                    .strokeBorder(
                        FoldclipTheme.Border.adaptiveStrokeColor(for: colorScheme),
                        lineWidth: FoldclipTheme.Border.onePixel(for: displayScale)
                    )
            )
    }
}

public extension View {
    func adaptiveImageOutline(cornerRadius: CGFloat = FoldclipTheme.Radius.row) -> some View {
        modifier(AdaptiveImageOutlineModifier(cornerRadius: cornerRadius))
    }

    func adaptiveSurfaceOutline(cornerRadius: CGFloat = FoldclipTheme.Radius.panel) -> some View {
        modifier(AdaptiveSurfaceOutlineModifier(cornerRadius: cornerRadius))
    }
}

/// Compact native keycap badge used for shortcut display and inline key hints.
public struct KeycapBadge: View {
    private let text: String
    private let isHighlighted: Bool
    private let minWidth: CGFloat?

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.displayScale) private var displayScale

    public init(_ text: String, isHighlighted: Bool = false, minWidth: CGFloat? = nil) {
        self.text = text
        self.isHighlighted = isHighlighted
        self.minWidth = minWidth
    }

    public var body: some View {
        let shape = RoundedRectangle(cornerRadius: FoldclipTheme.Radius.keycap, style: .continuous)
        Text(text)
            .font(.system(size: 11, weight: .medium))
            .monospacedDigit()
            .foregroundStyle(isHighlighted ? Color.accentColor : .secondary)
            .padding(.horizontal, 6)
            .padding(.vertical, 2)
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
