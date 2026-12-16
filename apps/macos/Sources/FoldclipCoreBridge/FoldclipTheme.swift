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
        public static let thumbnail: CGFloat = 3

        public static func inner(outer: CGFloat, padding: CGFloat) -> CGFloat {
            max(0, outer - padding)
        }
    }

    public enum Spacing {
        public static let xxs: CGFloat = 2
        public static let xs: CGFloat = 4
        public static let compact: CGFloat = 6
        public static let sm: CGFloat = 8
        public static let md: CGFloat = 12
        public static let lg: CGFloat = 16
        public static let xl: CGFloat = 20
    }

    public enum Border {
        public static let darkAlpha: CGFloat = 0.14
        public static let lightAlpha: CGFloat = 0.12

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

    public enum Surface {
        public static let lightFrostAlpha: CGFloat = 0.56
        public static let darkFrostAlpha: CGFloat = 0.0

        public static func panelOverlayAlpha(for colorScheme: ColorScheme) -> CGFloat {
            colorScheme == .dark ? darkFrostAlpha : lightFrostAlpha
        }

        public static func panelOverlayColor(for colorScheme: ColorScheme) -> Color {
            let alpha = panelOverlayAlpha(for: colorScheme)
            return alpha > 0 ? Color.white.opacity(alpha) : .clear
        }

        public static func controlFillAlpha(for colorScheme: ColorScheme) -> CGFloat {
            colorScheme == .dark ? 0.08 : 0.06
        }

        public static func controlFillColor(for colorScheme: ColorScheme) -> Color {
            Color.primary.opacity(controlFillAlpha(for: colorScheme))
        }

        public static func footerFillAlpha(for colorScheme: ColorScheme) -> CGFloat {
            colorScheme == .dark ? 0.06 : 0.05
        }

        public static func footerFillColor(for colorScheme: ColorScheme) -> Color {
            Color.primary.opacity(footerFillAlpha(for: colorScheme))
        }
    }

    public enum Contrast {
        public static var selectedSurfaceFillColor: Color {
            Color.accentColor
        }

        public static func primaryTextColor(isSelected: Bool) -> Color {
            isSelected ? Color.white : Color.primary
        }

        public static func secondaryTextAlpha(isSelected: Bool, for colorScheme: ColorScheme) -> CGFloat {
            if isSelected { return 0.86 }
            return colorScheme == .dark ? 0.68 : 0.64
        }

        public static func secondaryTextColor(isSelected: Bool, for colorScheme: ColorScheme) -> Color {
            primaryTextColor(isSelected: isSelected).opacity(
                secondaryTextAlpha(isSelected: isSelected, for: colorScheme)
            )
        }

        public static func iconAlpha(isSelected: Bool, for colorScheme: ColorScheme) -> CGFloat {
            if isSelected { return 0.90 }
            return colorScheme == .dark ? 0.72 : 0.68
        }

        public static func iconColor(isSelected: Bool, for colorScheme: ColorScheme) -> Color {
            primaryTextColor(isSelected: isSelected).opacity(
                iconAlpha(isSelected: isSelected, for: colorScheme)
            )
        }

        public static func sectionHeaderAlpha(for colorScheme: ColorScheme) -> CGFloat {
            colorScheme == .dark ? 0.66 : 0.62
        }

        public static func sectionHeaderColor(for colorScheme: ColorScheme) -> Color {
            Color.primary.opacity(sectionHeaderAlpha(for: colorScheme))
        }

        public static func placeholderAlpha(for colorScheme: ColorScheme) -> CGFloat {
            colorScheme == .dark ? 0.58 : 0.56
        }

        public static func placeholderColor(for colorScheme: ColorScheme) -> Color {
            Color.primary.opacity(placeholderAlpha(for: colorScheme))
        }

        public static func hintKeyAlpha(for colorScheme: ColorScheme) -> CGFloat {
            colorScheme == .dark ? 0.86 : 0.82
        }

        public static func hintKeyColor(for colorScheme: ColorScheme) -> Color {
            Color.primary.opacity(hintKeyAlpha(for: colorScheme))
        }

        public static func hintKeyFillColor(for colorScheme: ColorScheme) -> Color {
            Color.primary.opacity(colorScheme == .dark ? 0.12 : 0.09)
        }

        public static func hintLabelAlpha(for colorScheme: ColorScheme) -> CGFloat {
            colorScheme == .dark ? 0.72 : 0.68
        }

        public static func hintLabelColor(for colorScheme: ColorScheme) -> Color {
            Color.primary.opacity(hintLabelAlpha(for: colorScheme))
        }

        public static func slotBadgeTextColor(isSelected: Bool, for colorScheme: ColorScheme) -> Color {
            if isSelected { return Color.white }
            return Color.primary.opacity(colorScheme == .dark ? 0.76 : 0.72)
        }

        public static func slotBadgeFillAlpha(isSelected: Bool, for colorScheme: ColorScheme) -> CGFloat {
            if isSelected { return 0.22 }
            return colorScheme == .dark ? 0.12 : 0.09
        }

        public static func slotBadgeFillColor(isSelected: Bool, for colorScheme: ColorScheme) -> Color {
            primaryTextColor(isSelected: isSelected).opacity(
                slotBadgeFillAlpha(isSelected: isSelected, for: colorScheme)
            )
        }

        public static func guideLineAlpha(isSelected: Bool, for colorScheme: ColorScheme) -> CGFloat {
            if isSelected { return 0.28 }
            return colorScheme == .dark ? 0.14 : 0.12
        }

        public static func guideLineColor(isSelected: Bool, for colorScheme: ColorScheme) -> Color {
            primaryTextColor(isSelected: isSelected).opacity(
                guideLineAlpha(isSelected: isSelected, for: colorScheme)
            )
        }
    }
}

public struct FloatingPanelSurfaceModifier: ViewModifier {
    private let cornerRadius: CGFloat
    @Environment(\.colorScheme) private var colorScheme

    public init(cornerRadius: CGFloat = FoldclipTheme.Radius.panel) {
        self.cornerRadius = cornerRadius
    }

    public func body(content: Content) -> some View {
        content
            .background {
                ZStack {
                    Rectangle().fill(.regularMaterial)
                    FoldclipTheme.Surface.panelOverlayColor(for: colorScheme)
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: cornerRadius, style: .continuous))
            .adaptiveSurfaceOutline(cornerRadius: cornerRadius)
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

    func floatingPanelSurface(cornerRadius: CGFloat = FoldclipTheme.Radius.panel) -> some View {
        modifier(FloatingPanelSurfaceModifier(cornerRadius: cornerRadius))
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
