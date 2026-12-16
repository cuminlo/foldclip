import AppKit
import Carbon.HIToolbox
import Foundation

/// State the key translator needs beyond the event itself.
public struct PanelKeyContext: Equatable, Sendable {
    /// The search field has keyboard focus.
    public var searchFocused: Bool
    /// The search field shows only whitespace.
    public var searchTextEmpty: Bool
    /// `LocalPreferences.plainNumberKeySelectionEnabled`.
    public var plainNumberKeysEnabled: Bool
    /// Active IME composition (marked text) owns the keyboard until committed or cancelled.
    public var hasMarkedText: Bool

    public init(
        searchFocused: Bool,
        searchTextEmpty: Bool,
        plainNumberKeysEnabled: Bool,
        hasMarkedText: Bool = false
    ) {
        self.searchFocused = searchFocused
        self.searchTextEmpty = searchTextEmpty
        self.plainNumberKeysEnabled = plainNumberKeysEnabled
        self.hasMarkedText = hasMarkedText
    }

    public static let typing = PanelKeyContext(searchFocused: true, searchTextEmpty: false, plainNumberKeysEnabled: false)
}

/// Turns an `NSEvent` into a `PanelKey`. `nil` means the event belongs to the text field.
///
/// Shift is tolerated on the navigation keys (⇧Tab, ⇧↓…) so the keys keep working with
/// Caps Lock or a held Shift; plain digits are never taken while the user types a search.
public enum PanelKeyTranslator {
    private static let digits: [Int: Int] = [
        kVK_ANSI_0: 0, kVK_ANSI_1: 1, kVK_ANSI_2: 2, kVK_ANSI_3: 3, kVK_ANSI_4: 4,
        kVK_ANSI_5: 5, kVK_ANSI_6: 6, kVK_ANSI_7: 7, kVK_ANSI_8: 8, kVK_ANSI_9: 9,
    ]

    public static func key(for event: NSEvent, context: PanelKeyContext) -> PanelKey? {
        key(keyCode: event.keyCode, modifierFlags: event.modifierFlags, context: context)
    }

    public static func key(keyCode: UInt16, modifierFlags: NSEvent.ModifierFlags, context: PanelKeyContext) -> PanelKey? {
        guard !context.hasMarkedText else { return nil }
        let modifiers = modifierFlags.intersection(.deviceIndependentFlagsMask)
            .intersection([.command, .option, .control, .shift])
        let code = Int(keyCode)
        switch modifiers {
        case .command:
            switch code {
            case kVK_ANSI_P: return .commandP
            case kVK_ANSI_S: return .commandS
            case kVK_Delete: return .commandDelete
            default: return digits[code].map { .commandDigit($0) }
            }
        case [], .shift:
            return plainKey(code: code, context: context)
        case .option:
            switch code {
            case kVK_Return, kVK_ANSI_KeypadEnter: return .optionEnter
            case kVK_Delete: return .optionDelete
            default: return nil
            }
        case .control:
            switch code {
            case kVK_ANSI_P: return .up
            case kVK_ANSI_N: return .down
            default: return nil
            }
        default:
            return nil
        }
    }

    private static func plainKey(code: Int, context: PanelKeyContext) -> PanelKey? {
        switch code {
        case kVK_UpArrow: return .up
        case kVK_DownArrow: return .down
        case kVK_LeftArrow: return .left
        case kVK_RightArrow: return .right
        case kVK_Return, kVK_ANSI_KeypadEnter: return .enter
        case kVK_Tab: return .tab
        case kVK_Escape: return .escape
        case kVK_Space:
            // A space is text while the search field holds a query.
            guard !(context.searchFocused && !context.searchTextEmpty) else { return nil }
            return .space
        default:
            guard context.plainNumberKeysEnabled, context.searchTextEmpty, let digit = digits[code] else {
                return nil
            }
            return .digit(digit)
        }
    }
}
