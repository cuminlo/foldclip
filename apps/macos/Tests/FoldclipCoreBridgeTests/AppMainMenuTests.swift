import AppKit
import Testing
import FoldclipCoreBridge

@MainActor
@Suite("AppMainMenu")
struct AppMainMenuTests {
    @Test("The Edit menu supplies the standard text key equivalents through the responder chain")
    func editMenuKeyEquivalents() throws {
        let menu = AppMainMenu.make(appName: "Foldclip", about: {})

        let appMenu = try #require(menu.items.first { $0.title == "Foldclip" }?.submenu)
        let quit = try #require(appMenu.items.first { $0.title == "退出 Foldclip" })
        #expect(quit.keyEquivalent == "q")
        #expect(quit.keyEquivalentModifierMask == [.command])
        #expect(quit.action == #selector(NSApplication.terminate(_:)))

        let edit = try #require(menu.items.first { $0.title == "编辑" }?.submenu)
        let items = edit.items.filter { !$0.isSeparatorItem }
        #expect(items.map(\.title) == ["撤销", "重做", "剪切", "复制", "粘贴", "全选"])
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

    @Test("The app menu's About item runs the injected action instead of the standard About panel")
    func aboutMenuItem() throws {
        var opened = 0
        let menu = AppMainMenu.make(appName: "Foldclip", about: { opened += 1 })

        let appMenu = try #require(menu.items.first { $0.title == "Foldclip" }?.submenu)
        let about = try #require(appMenu.items.first { $0.title == "关于 Foldclip" })
        #expect(about.keyEquivalent.isEmpty)
        #expect(about.action != #selector(NSApplication.orderFrontStandardAboutPanel(_:)))

        let action = try #require(about.action)
        _ = about.target?.perform(action, with: about)
        #expect(opened == 1)
    }
}
