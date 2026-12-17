import AppKit
import SwiftUI

/// What the About window shows. Name and version come from the app bundle; links, credits and
/// copyright are fixed copy (the app ships Chinese only).
public struct AboutInfo {
    public struct Link: Equatable {
        public let title: String
        public let url: URL

        public init(title: String, url: URL) {
            self.title = title
            self.url = url
        }
    }

    public static let repositoryURL = URL(string: "https://github.com/cuminlo/foldclip")!
    public static let issuesURL = URL(string: "https://github.com/cuminlo/foldclip/issues")!
    public static let acknowledgements = "灵感来自 Maccy 与 Clipy"
    /// Year matches LICENSE.
    public static let copyright = "Copyright © 2026 Cumin"
    /// Only shown when running unpackaged (`swift run`); the app bundle carries the version that
    /// `scripts/bundle-macos-app.sh` parses from `core/Cargo.toml`.
    public static let unpackagedVersion = "0.1.0"

    public let appName: String
    public let icon: NSImage?
    public let versionLine: String
    public let links: [Link]
    public let acknowledgements: String
    public let copyright: String

    public init(
        appName: String,
        icon: NSImage?,
        versionLine: String,
        links: [Link],
        acknowledgements: String = AboutInfo.acknowledgements,
        copyright: String = AboutInfo.copyright
    ) {
        self.appName = appName
        self.icon = icon
        self.versionLine = versionLine
        self.links = links
        self.acknowledgements = acknowledgements
        self.copyright = copyright
    }

    /// Reads the bundle. An unpackaged binary has no Info.plist: the name falls back to
    /// "Foldclip", the version to `unpackagedVersion`, and the build number is omitted.
    /// `icon` nil means the application icon.
    @MainActor
    public init(bundle: Bundle = .main, icon: NSImage? = nil) {
        self.init(
            appName: Self.nonEmpty(bundle.object(forInfoDictionaryKey: "CFBundleName") as? String) ?? "Foldclip",
            icon: icon ?? NSApp?.applicationIconImage,
            versionLine: Self.versionLine(
                shortVersion: Self.nonEmpty(bundle.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String)
                    ?? Self.unpackagedVersion,
                build: Self.nonEmpty(bundle.object(forInfoDictionaryKey: "CFBundleVersion") as? String)
            ),
            links: [
                Link(title: "GitHub", url: Self.repositoryURL),
                Link(title: "问题反馈", url: Self.issuesURL),
            ]
        )
    }

    /// 「版本 0.1.0 (63)」; the build number is dropped when the bundle has none.
    public static func versionLine(shortVersion: String, build: String?) -> String {
        guard let build else { return "版本 \(shortVersion)" }
        return "版本 \(shortVersion) (\(build))"
    }

    private static func nonEmpty(_ value: String?) -> String? {
        guard let value, !value.isEmpty else { return nil }
        return value
    }
}

/// Owns the single About window. The status menu and the app menu both route here, and every
/// activation re-shows the same window instead of recreating it.
@MainActor
public final class AboutWindowController: NSWindowController {
    public static let contentSize = NSSize(width: 280, height: 260)

    public let info: AboutInfo

    public init(info: AboutInfo? = nil) {
        let info = info ?? AboutInfo()
        self.info = info
        let window = NSWindow(contentViewController: NSHostingController(rootView: AboutView(info: info)))
        window.title = "关于 \(info.appName)"
        window.titleVisibility = .hidden
        window.styleMask = [.titled, .closable]
        window.isReleasedWhenClosed = false
        window.setContentSize(Self.contentSize)
        window.center()
        super.init(window: window)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) is not supported")
    }

    public func show() {
        guard let window else { return }
        window.makeKeyAndOrderFront(nil)
        NSApp.activate()
    }
}

/// Maccy-style layout: icon, name, version and links, with the credits pinned to the bottom.
private struct AboutView: View {
    let info: AboutInfo
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        VStack(spacing: FoldclipTheme.Spacing.md) {
            if let icon = info.icon {
                Image(nsImage: icon)
                    .resizable()
                    .frame(width: 64, height: 64)
            }
            Text(info.appName)
                .font(.title2.weight(.semibold))
            Text(info.versionLine)
                .font(.callout)
                .foregroundStyle(secondary)
            HStack(spacing: FoldclipTheme.Spacing.compact) {
                ForEach(Array(info.links.enumerated()), id: \.offset) { index, link in
                    if index > 0 {
                        Text("|").foregroundStyle(secondary)
                    }
                    Link(link.title, destination: link.url)
                }
            }
            .font(.callout)
            Spacer(minLength: 0)
            VStack(spacing: FoldclipTheme.Spacing.xs) {
                Text(info.acknowledgements)
                Text(info.copyright)
            }
            .font(.caption)
            .foregroundStyle(secondary)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .padding(FoldclipTheme.Spacing.xl)
    }

    private var secondary: Color {
        FoldclipTheme.Contrast.secondaryTextColor(isSelected: false, for: colorScheme)
    }
}
