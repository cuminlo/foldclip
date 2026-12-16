import CoreGraphics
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
}
