import AppKit
import FoldclipCoreBridge

@MainActor
final class FoldclipAppDelegate: NSObject, NSApplicationDelegate {
    private var statusItem: NSStatusItem?

    func applicationDidFinishLaunching(_ notification: Notification) {
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        if let button = item.button {
            if let symbolImage = NSImage(
                systemSymbolName: "doc.on.clipboard",
                accessibilityDescription: "Foldclip"
            ) {
                symbolImage.isTemplate = true
                button.image = symbolImage
            } else {
                button.title = "Foldclip"
            }
            button.toolTip = "Foldclip \(FoldclipBridgeInfo.coreVersionString)"
        }

        let menu = NSMenu()
        let versionItem = NSMenuItem(
            title: "Foldclip \(FoldclipBridgeInfo.coreVersionString)",
            action: nil,
            keyEquivalent: ""
        )
        versionItem.isEnabled = false
        menu.addItem(versionItem)
        menu.addItem(.separator())

        let quitItem = NSMenuItem(
            title: "Quit Foldclip",
            action: #selector(NSApplication.terminate(_:)),
            keyEquivalent: "q"
        )
        menu.addItem(quitItem)

        item.menu = menu
        statusItem = item
    }
}

@main
enum FoldclipAppMain {
    @MainActor
    static func main() {
        let app = NSApplication.shared
        let delegate = FoldclipAppDelegate()
        app.setActivationPolicy(.accessory)
        app.delegate = delegate
        withExtendedLifetime(delegate) {
            app.run()
        }
    }
}
