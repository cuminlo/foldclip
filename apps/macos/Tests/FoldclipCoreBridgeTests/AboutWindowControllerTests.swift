import AppKit
import Testing
import FoldclipCoreBridge

@MainActor
@Suite("AboutWindowController")
struct AboutWindowControllerTests {
    @Test("The version line shows the bundle version and build number, drops a missing build, and labels an unpackaged binary")
    func versionLine() {
        #expect(AboutInfo.versionLine(shortVersion: "0.1.0", build: "63") == "版本 0.1.0 (63)")
        #expect(AboutInfo.versionLine(shortVersion: "0.1.0", build: nil) == "版本 0.1.0")
        #expect(AboutInfo.versionLine(shortVersion: nil, build: nil) == "开发版")
    }

    @Test("Bundle info is read from the Info.plist; an unpackaged binary falls back without a build number")
    func bundleInfo() throws {
        let root = try TestFixtures.makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(at: root) }

        let unpackaged = AboutInfo(bundle: try #require(Bundle(path: root.path)), icon: nil)
        #expect(unpackaged.appName == "Foldclip")
        #expect(unpackaged.versionLine == "开发版")

        let packaged = root.appendingPathComponent("Packaged.app", isDirectory: true)
        try FileManager.default.createDirectory(at: packaged, withIntermediateDirectories: true)
        try """
        <?xml version="1.0" encoding="UTF-8"?>
        <!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
        <plist version="1.0"><dict>
            <key>CFBundleName</key><string>Foldclip</string>
            <key>CFBundleShortVersionString</key><string>1.2.3</string>
            <key>CFBundleVersion</key><string>45</string>
        </dict></plist>
        """.write(to: packaged.appendingPathComponent("Info.plist"), atomically: true, encoding: .utf8)

        let info = AboutInfo(bundle: try #require(Bundle(path: packaged.path)), icon: nil)
        #expect(info.appName == "Foldclip")
        #expect(info.versionLine == "版本 1.2.3 (45)")
        #expect(info.links == [
            AboutInfo.Link(title: "GitHub", url: AboutInfo.repositoryURL),
            AboutInfo.Link(title: "问题反馈", url: AboutInfo.issuesURL),
        ])
    }

    @Test("The About window is a closable, non-resizable 280×260 window titled「关于 Foldclip」with the title text hidden")
    func windowChrome() throws {
        let controller = AboutWindowController(info: AboutInfo(
            appName: "Foldclip",
            icon: nil,
            versionLine: "版本 0.1.0 (63)",
            links: [AboutInfo.Link(title: "GitHub", url: AboutInfo.repositoryURL)]
        ))
        let window = try #require(controller.window)

        #expect(window.title == "关于 Foldclip")
        #expect(window.titleVisibility == .hidden)
        #expect(window.styleMask == [.titled, .closable])
        #expect(window.isReleasedWhenClosed == false)
        #expect(window.contentRect(forFrameRect: window.frame).size == AboutWindowController.contentSize)
    }
}
