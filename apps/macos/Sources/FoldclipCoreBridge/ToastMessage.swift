import Foundation

/// An action offered as a button on a toast.
public enum ToastAction: Equatable, Sendable {
    /// Opens「系统设置 › 隐私与安全性 › 辅助功能」, the same pane the settings window opens.
    case openAccessibilitySettings

    public var title: String {
        switch self {
        case .openAccessibilitySettings:
            return "打开系统设置…"
        }
    }
}

/// A brief non-blocking toast: its text and an optional action button. Plain messages are
/// written as string literals (`showNotice("已删除")`).
public struct ToastMessage: Equatable, Sendable, ExpressibleByStringLiteral {
    public var text: String
    public var action: ToastAction?

    public init(_ text: String, action: ToastAction? = nil) {
        self.text = text
        self.action = action
    }

    public init(stringLiteral value: String) {
        self.init(value)
    }
}
