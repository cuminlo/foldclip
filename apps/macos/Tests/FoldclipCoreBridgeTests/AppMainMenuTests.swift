import AppKit
import Testing
import FoldclipCoreBridge

@MainActor
@Suite("AppMainMenu")
struct AppMainMenuTests {
    @Test("The Edit menu supplies the standard text key equivalents through the responder chain")
    func editMenuKeyEquivalents() throws {
        let menu = AppMainMenu.make(appName: "Foldclip")

        let appMenu = try #require(menu.items.first { $0.title == "Foldclip" }?.submenu)
        let quit = try #require(appMenu.items.first { $0.title == "Quit Foldclip" })
        #expect(quit.keyEquivalent == "q")
        #expect(quit.keyEquivalentModifierMask == [.command])
        #expect(quit.action == #selector(NSApplication.terminate(_:)))

        let edit = try #require(menu.items.first { $0.title == "Edit" }?.submenu)
        let items = edit.items.filter { !$0.isSeparatorItem }
        #expect(items.map(\.title) == ["Undo", "Redo", "Cut", "Copy", "Paste", "Select All"])
        #expect(items.map(\.keyEquivalent) == ["z", "z", "x", "c", "v", "a"])
        #expect(items.map(\.keyEquivalentModifierMask) == [.command, [.command, .shift], .command, .command, .command, .command])
        #expect(items.map(\.action) == [
            Selector(("undo:")),
            Selector(("redo:")),
            #selector(NSText.cut(_:)),
            #selector(NSText.copy(_:)),
            #selector(NSText.paste(_:)),
            #selector(NSText.selectAll(_:)),
        ])
        // No target: each action travels down the responder chain of the key window.
        #expect(items.allSatisfy { $0.target == nil })
    }
}
