import AppKit

/// The application main menu. The app runs as an `.accessory` process, so AppKit never builds
/// one on its own; without an Edit menu no text field has key equivalents for Undo, Cut, Copy,
/// Paste or Select All. Every item targets the responder chain, so it acts on the first
/// responder of whichever window is key — the nonactivating panel included.
public enum AppMainMenu {
    /// `about` replaces the standard About panel: this item and the status menu open the same window.
    @MainActor
    public static func make(appName: String = "Foldclip", about: @escaping () -> Void) -> NSMenu {
        let mainMenu = NSMenu()

        let appMenu = NSMenu(title: appName)
        appMenu.addItem(ActionMenuItem("关于 \(appName)", handler: about))
        appMenu.addItem(.separator())
        appMenu.addItem(menuItem("退出 \(appName)", action: #selector(NSApplication.terminate(_:)), key: "q", modifiers: [.command]))
        let appItem = mainMenu.addItem(withTitle: appName, action: nil, keyEquivalent: "")
        appItem.submenu = appMenu

        let editMenu = NSMenu(title: "编辑")
        editMenu.addItem(menuItem("撤销", action: Selector(("undo:")), key: "z", modifiers: [.command]))
        editMenu.addItem(menuItem("重做", action: Selector(("redo:")), key: "z", modifiers: [.command, .shift]))
        editMenu.addItem(.separator())
        editMenu.addItem(menuItem("剪切", action: #selector(NSText.cut(_:)), key: "x", modifiers: [.command]))
        editMenu.addItem(menuItem("复制", action: #selector(NSText.copy(_:)), key: "c", modifiers: [.command]))
        editMenu.addItem(menuItem("粘贴", action: #selector(NSText.paste(_:)), key: "v", modifiers: [.command]))
        editMenu.addItem(.separator())
        editMenu.addItem(menuItem("全选", action: #selector(NSText.selectAll(_:)), key: "a", modifiers: [.command]))
        let editItem = mainMenu.addItem(withTitle: "编辑", action: nil, keyEquivalent: "")
        editItem.submenu = editMenu

        return mainMenu
    }

    /// Installs the menu as `NSApp.mainMenu`; the previous one is replaced.
    @MainActor
    public static func install(appName: String = "Foldclip", about: @escaping () -> Void) {
        NSApplication.shared.mainMenu = make(appName: appName, about: about)
    }

    /// A menu item with no target: the action travels down the responder chain of the key window.
    private static func menuItem(_ title: String, action: Selector, key: String, modifiers: NSEvent.ModifierFlags) -> NSMenuItem {
        let item = NSMenuItem(title: title, action: action, keyEquivalent: key)
        item.keyEquivalentModifierMask = modifiers
        item.target = nil
        return item
    }
}

/// A menu item that runs a closure; it is its own target, so the responder chain is not consulted.
@MainActor
private final class ActionMenuItem: NSMenuItem {
    private let handler: () -> Void

    init(_ title: String, handler: @escaping () -> Void) {
        self.handler = handler
        super.init(title: title, action: #selector(run), keyEquivalent: "")
        target = self
    }

    @available(*, unavailable)
    required init(coder: NSCoder) {
        fatalError("init(coder:) is not supported")
    }

    @objc private func run() {
        handler()
    }
}
