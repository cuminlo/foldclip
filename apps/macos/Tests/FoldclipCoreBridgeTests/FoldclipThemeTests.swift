import CoreGraphics
import SwiftUI
import Testing
import FoldclipCoreBridge

@Suite("FoldclipTheme")
struct FoldclipThemeTests {
    @Test("concentric inner radius subtracts padding and clamps at zero")
    func concentricRadius() {
        let controlRadius = FoldclipTheme.Radius.inner(outer: FoldclipTheme.Radius.panel, padding: 6)
        #expect(controlRadius == 6)

        let capsuleInnerRadius = FoldclipTheme.Radius.inner(outer: controlRadius, padding: 2)
        #expect(capsuleInnerRadius == 4)

        let previewImageRadius = FoldclipTheme.Radius.inner(
            outer: FoldclipTheme.Radius.panel,
            padding: FoldclipTheme.Spacing.sm
        )
        #expect(previewImageRadius == 4)

        #expect(FoldclipTheme.Radius.inner(outer: 8, padding: 8) == 0)
        #expect(FoldclipTheme.Radius.inner(outer: 8, padding: 12) == 0)
    }

    @Test("onePixel computes crisp hairlines and falls back to 1x on non-positive scales")
    func onePixelScale() {
        #expect(FoldclipTheme.Border.onePixel(for: 1) == 1)
        #expect(FoldclipTheme.Border.onePixel(for: 2) == 0.5)
        #expect(abs(FoldclipTheme.Border.onePixel(for: 3) - (1.0 / 3.0)) < 0.0001)
        #expect(FoldclipTheme.Border.onePixel(for: 0) == 1)
        #expect(FoldclipTheme.Border.onePixel(for: -2) == 1)
    }

    @Test("adaptiveStrokeCGColor returns pure white in dark mode and pure black in light mode")
    func adaptiveStrokeCGColor() {
        let dark = FoldclipTheme.Border.adaptiveStrokeCGColor(isDark: true)
        #expect(abs(dark.alpha - FoldclipTheme.Border.darkAlpha) < 0.0001)
        if let components = dark.components, components.count >= 2 {
            #expect(abs(components[0] - 1.0) < 0.0001)
        }

        let light = FoldclipTheme.Border.adaptiveStrokeCGColor(isDark: false)
        #expect(abs(light.alpha - FoldclipTheme.Border.lightAlpha) < 0.0001)
        if let components = light.components, components.count >= 2 {
            #expect(abs(components[0] - 0.0) < 0.0001)
        }
    }

    @Test("Surface tokens apply bright frost wash only in light mode and restrain fill alphas")
    func surfaceTokens() {
        let lightOverlay = FoldclipTheme.Surface.panelOverlayAlpha(for: .light)
        #expect((0.45...0.70).contains(lightOverlay))
        #expect(FoldclipTheme.Surface.panelOverlayAlpha(for: .dark) == 0)

        for scheme in [ColorScheme.light, ColorScheme.dark] {
            let controlAlpha = FoldclipTheme.Surface.controlFillAlpha(for: scheme)
            #expect(controlAlpha > 0 && controlAlpha < 0.2)

            let footerAlpha = FoldclipTheme.Surface.footerFillAlpha(for: scheme)
            #expect(footerAlpha > 0 && footerAlpha < 0.2)
        }
    }

    @Test("Contrast tokens lift unselected readability and invert selected rows")
    func contrastTokens() {
        for scheme in [ColorScheme.light, ColorScheme.dark] {
            #expect(FoldclipTheme.Contrast.secondaryTextAlpha(isSelected: false, for: scheme) >= 0.55)
            #expect(FoldclipTheme.Contrast.sectionHeaderAlpha(for: scheme) >= 0.55)
            #expect(FoldclipTheme.Contrast.placeholderAlpha(for: scheme) >= 0.55)
            #expect(FoldclipTheme.Contrast.iconAlpha(isSelected: false, for: scheme) >= 0.55)

            let hintKeyAlpha = FoldclipTheme.Contrast.hintKeyAlpha(for: scheme)
            let hintLabelAlpha = FoldclipTheme.Contrast.hintLabelAlpha(for: scheme)
            #expect(hintKeyAlpha >= 0.55)
            #expect(hintLabelAlpha >= 0.55)
            #expect(hintKeyAlpha > hintLabelAlpha)

            #expect(FoldclipTheme.Contrast.secondaryTextAlpha(isSelected: true, for: scheme) >= 0.80)
            #expect(FoldclipTheme.Contrast.iconAlpha(isSelected: true, for: scheme) >= 0.85)

            let selectedSlotAlpha = FoldclipTheme.Contrast.slotBadgeFillAlpha(isSelected: true, for: scheme)
            #expect((0.15...0.35).contains(selectedSlotAlpha))

            let unselectedSlotAlpha = FoldclipTheme.Contrast.slotBadgeFillAlpha(isSelected: false, for: scheme)
            #expect(unselectedSlotAlpha > 0 && unselectedSlotAlpha < 0.20)
        }
    }

    @Test("Guide line contrast tokens stay faint when unselected and legible when selected")
    func guideLineTokens() {
        for scheme in [ColorScheme.light, ColorScheme.dark] {
            let unselected = FoldclipTheme.Contrast.guideLineAlpha(isSelected: false, for: scheme)
            #expect((0.08...0.20).contains(unselected))

            let selected = FoldclipTheme.Contrast.guideLineAlpha(isSelected: true, for: scheme)
            #expect((0.20...0.40).contains(selected))
        }
    }
}
