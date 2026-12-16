import AppKit

/// The application main menu. The app runs as an `.accessory` process, so AppKit never builds
/// one on its own; without an Edit menu no text field has key equivalents for Undo, Cut, Copy,
/// Paste or Select All. Every item targets the responder chain, so it acts on the first
/// responder of whichever window is key — the nonactivating panel included.
public enum AppMainMenu {
    public static func make(appName: String = "Foldclip") -> NSMenu {
        let mainMenu = NSMenu()

        let appMenu = NSMenu(title: appName)
        appMenu.addItem(withTitle: "About \(appName)", action: #selector(NSApplication.orderFrontStandardAboutPanel(_:)), keyEquivalent: "")
        appMenu.addItem(.separator())
        appMenu.addItem(menuItem("Quit \(appName)", action: #selector(NSApplication.terminate(_:)), key: "q", modifiers: [.command]))
        let appItem = mainMenu.addItem(withTitle: appName, action: nil, keyEquivalent: "")
        appItem.submenu = appMenu

        let editMenu = NSMenu(title: "Edit")
        editMenu.addItem(menuItem("Undo", action: Selector(("undo:")), key: "z", modifiers: [.command]))
        editMenu.addItem(menuItem("Redo", action: Selector(("redo:")), key: "z", modifiers: [.command, .shift]))
        editMenu.addItem(.separator())
        editMenu.addItem(menuItem("Cut", action: #selector(NSText.cut(_:)), key: "x", modifiers: [.command]))
        editMenu.addItem(menuItem("Copy", action: #selector(NSText.copy(_:)), key: "c", modifiers: [.command]))
        editMenu.addItem(menuItem("Paste", action: #selector(NSText.paste(_:)), key: "v", modifiers: [.command]))
        editMenu.addItem(.separator())
        editMenu.addItem(menuItem("Select All", action: #selector(NSText.selectAll(_:)), key: "a", modifiers: [.command]))
        let editItem = mainMenu.addItem(withTitle: "Edit", action: nil, keyEquivalent: "")
        editItem.submenu = editMenu

        return mainMenu
    }

    /// Installs the menu as `NSApp.mainMenu`; the previous one is replaced.
    @MainActor
    public static func install(appName: String = "Foldclip") {
        NSApplication.shared.mainMenu = make(appName: appName)
    }

    /// A menu item with no target: the action travels down the responder chain of the key window.
    private static func menuItem(_ title: String, action: Selector, key: String, modifiers: NSEvent.ModifierFlags) -> NSMenuItem {
        let item = NSMenuItem(title: title, action: action, keyEquivalent: key)
        item.keyEquivalentModifierMask = modifiers
        item.target = nil
        return item
    }
}
