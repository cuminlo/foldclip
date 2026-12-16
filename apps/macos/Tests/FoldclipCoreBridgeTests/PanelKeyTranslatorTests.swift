import AppKit
import Carbon
import Foundation
import Testing
@testable import FoldclipCoreBridge

@Suite("PanelKeyTranslator")
struct PanelKeyTranslatorTests {
    private typealias Context = PanelKeyContext

    private func key(_ keyCode: Int, _ flags: NSEvent.ModifierFlags = [], context: Context) -> PanelKey? {
        PanelKeyTranslator.key(keyCode: UInt16(keyCode), modifierFlags: flags, context: context)
    }

    @Test("Arrow keys, Return, Tab, Esc and Space route regardless of the search field")
    func navigationKeys() {
        let typing = Context(searchFocused: true, searchTextEmpty: false, plainNumberKeysEnabled: true)
        let browsing = Context(searchFocused: false, searchTextEmpty: true, plainNumberKeysEnabled: false)

        for context in [typing, browsing] {
            #expect(key(kVK_UpArrow, context: context) == .up)
            #expect(key(kVK_DownArrow, context: context) == .down)
            #expect(key(kVK_LeftArrow, context: context) == .left)
            #expect(key(kVK_RightArrow, context: context) == .right)
            #expect(key(kVK_Return, context: context) == .enter)
            #expect(key(kVK_ANSI_KeypadEnter, context: context) == .enter)
            #expect(key(kVK_Tab, context: context) == .tab)
            #expect(key(kVK_Escape, context: context) == .escape)
        }

        // Space is a preview unless it would be typed into a non-empty search field.
        let focusedEmpty = Context(searchFocused: true, searchTextEmpty: true, plainNumberKeysEnabled: false)
        #expect(key(kVK_Space, context: browsing) == .space)
        #expect(key(kVK_Space, context: focusedEmpty) == .space)
        #expect(key(kVK_Space, context: typing) == nil)
    }

    @Test("Letters typed into the search field stay text")
    func typingIsNotACommand() {
        let typing = Context(searchFocused: true, searchTextEmpty: false, plainNumberKeysEnabled: true)

        #expect(key(kVK_ANSI_V, context: typing) == nil)
        #expect(key(kVK_ANSI_V, .shift, context: typing) == nil)
        #expect(key(kVK_ANSI_5, context: typing) == nil)
        #expect(key(kVK_ANSI_5, context: Context(searchFocused: false, searchTextEmpty: false, plainNumberKeysEnabled: true)) == nil)
    }

    @Test("Plain number keys select slots only when enabled and nothing is being typed")
    func plainDigits() {
        let enabled = Context(searchFocused: false, searchTextEmpty: true, plainNumberKeysEnabled: true)
        #expect(key(kVK_ANSI_1, context: enabled) == .digit(1))
        #expect(key(kVK_ANSI_0, context: enabled) == .digit(0))
        #expect(key(kVK_ANSI_9, .shift, context: enabled) == .digit(9))

        let disabled = Context(searchFocused: false, searchTextEmpty: true, plainNumberKeysEnabled: false)
        #expect(key(kVK_ANSI_1, context: disabled) == nil)
    }

    @Test("Command shortcuts: ⌘1…0, ⌘P, ⌘S, ⌘⌫; Option+Return / ⌥⌫; Ctrl+P/N as Up/Down")
    func modifiedKeys() {
        let context = Context(searchFocused: true, searchTextEmpty: false, plainNumberKeysEnabled: false)

        #expect(key(kVK_ANSI_1, .command, context: context) == .commandDigit(1))
        #expect(key(kVK_ANSI_0, [.command, .capsLock, .numericPad], context: context) == .commandDigit(0))
        #expect(key(kVK_ANSI_P, .command, context: context) == .commandP)
        #expect(key(kVK_ANSI_S, .command, context: context) == .commandS)
        #expect(key(kVK_Delete, .command, context: context) == .commandDelete)
        #expect(key(kVK_Return, .option, context: context) == .optionEnter)
        #expect(key(kVK_ANSI_KeypadEnter, .option, context: context) == .optionEnter)
        #expect(key(kVK_Delete, .option, context: context) == .optionDelete)
        #expect(key(kVK_ANSI_P, .control, context: context) == .up)
        #expect(key(kVK_ANSI_N, .control, context: context) == .down)
        #expect(key(kVK_ANSI_B, .control, context: context) == nil)
    }

    @Test("Unknown combinations are left to the responder chain")
    func unknownCombinations() {
        let context = Context(searchFocused: false, searchTextEmpty: true, plainNumberKeysEnabled: false)

        #expect(key(kVK_ANSI_X, [.command, .option], context: context) == nil)
        #expect(key(kVK_ANSI_P, [.command, .shift], context: context) == nil)
        #expect(key(kVK_ANSI_P, [.control, .shift], context: context) == nil)
        #expect(key(kVK_ANSI_V, .option, context: context) == nil)
        #expect(key(kVK_F5, context: context) == nil)
    }

    @Test("IME marked text passes every key through to the input method")
    func imeMarkedTextPassesAllKeysThrough() {
        let contexts = [
            Context(searchFocused: true, searchTextEmpty: true, plainNumberKeysEnabled: false, hasMarkedText: true),
            Context(searchFocused: true, searchTextEmpty: false, plainNumberKeysEnabled: false, hasMarkedText: true),
            Context(searchFocused: true, searchTextEmpty: true, plainNumberKeysEnabled: true, hasMarkedText: true),
            Context(searchFocused: false, searchTextEmpty: true, plainNumberKeysEnabled: true, hasMarkedText: true),
        ]
        let digitKeyCodes = [
            kVK_ANSI_0, kVK_ANSI_1, kVK_ANSI_2, kVK_ANSI_3, kVK_ANSI_4,
            kVK_ANSI_5, kVK_ANSI_6, kVK_ANSI_7, kVK_ANSI_8, kVK_ANSI_9,
        ]
        let navigationKeyCodes = [
            kVK_Space,
            kVK_UpArrow, kVK_DownArrow, kVK_LeftArrow, kVK_RightArrow,
            kVK_Return, kVK_ANSI_KeypadEnter, kVK_Tab, kVK_Escape,
        ]
        let modifiedShortcuts: [(Int, NSEvent.ModifierFlags)] = [
            (kVK_ANSI_1, .command),
            (kVK_ANSI_0, .command),
            (kVK_ANSI_P, .command),
            (kVK_ANSI_S, .command),
            (kVK_Delete, .command),
            (kVK_Return, .option),
            (kVK_Delete, .option),
            (kVK_ANSI_P, .control),
            (kVK_ANSI_N, .control),
            (kVK_Tab, .shift),
            (kVK_DownArrow, .shift),
        ]

        for context in contexts {
            for code in digitKeyCodes + navigationKeyCodes {
                #expect(key(code, context: context) == nil)
            }
            for (code, flags) in modifiedShortcuts {
                #expect(key(code, flags, context: context) == nil)
            }
        }
    }

    @Test("Explicit hasMarkedText false preserves Space preview and typing behavior")
    func nonMarkedTextPreservesBehavior() {
        let focusedEmpty = Context(searchFocused: true, searchTextEmpty: true, plainNumberKeysEnabled: false, hasMarkedText: false)
        let focusedTyping = Context(searchFocused: true, searchTextEmpty: false, plainNumberKeysEnabled: true, hasMarkedText: false)
        let browsingWithDigits = Context(searchFocused: false, searchTextEmpty: true, plainNumberKeysEnabled: true, hasMarkedText: false)

        #expect(key(kVK_Space, context: focusedEmpty) == .space)
        #expect(key(kVK_Space, context: focusedTyping) == nil)
        #expect(key(kVK_UpArrow, context: focusedEmpty) == .up)
        #expect(key(kVK_Escape, context: focusedTyping) == .escape)
        #expect(key(kVK_ANSI_1, context: browsingWithDigits) == .digit(1))
        #expect(key(kVK_ANSI_S, .command, context: focusedEmpty) == .commandS)
    }

    @MainActor
    @Test("First responder marked text detection inspects NSTextInputClient state")
    func firstResponderMarkedTextDetection() {
        #expect(FloatingPanelController.hasMarkedText(in: nil) == false)
        #expect(FloatingPanelController.hasMarkedText(in: NSResponder()) == false)

        let textView = NSTextView()
        #expect(FloatingPanelController.hasMarkedText(in: textView) == false)

        textView.setMarkedText(
            "ni",
            selectedRange: NSRange(location: 2, length: 0),
            replacementRange: NSRange(location: NSNotFound, length: 0)
        )
        #expect(FloatingPanelController.hasMarkedText(in: textView) == true)

        textView.unmarkText()
        #expect(FloatingPanelController.hasMarkedText(in: textView) == false)
    }
}

@Suite("SearchHighlight")
struct SearchHighlightTests {
    @Test("Every query token is highlighted case-insensitively with the gaps kept as plain segments")
    func multipleTokens() {
        let segments = SearchHighlight.segments(of: "Deploy to PROD today", matching: "prod dep")

        #expect(segments == [
            .init(text: "Dep", isMatch: true),
            .init(text: "loy to ", isMatch: false),
            .init(text: "PROD", isMatch: true),
            .init(text: " today", isMatch: false),
        ])
    }

    @Test("Repeated hits, empty queries and misses")
    func edgeCases() {
        #expect(SearchHighlight.segments(of: "aa aa", matching: "a") == [
            .init(text: "a", isMatch: true), .init(text: "a", isMatch: true), .init(text: " ", isMatch: false),
            .init(text: "a", isMatch: true), .init(text: "a", isMatch: true),
        ])
        #expect(SearchHighlight.segments(of: "clip", matching: "   ") == [.init(text: "clip", isMatch: false)])
        #expect(SearchHighlight.segments(of: "clip", matching: "zzz") == [.init(text: "clip", isMatch: false)])
        #expect(SearchHighlight.segments(of: "", matching: "zzz") == [.init(text: "", isMatch: false)])
        #expect(SearchHighlight.segments(of: "café", matching: "cafe") == [.init(text: "café", isMatch: true)])
    }
}
