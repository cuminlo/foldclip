import AppKit
import Observation

/// Menu bar item for Foldclip: template icon with three states, the menu, and the actions
/// behind it (injected by the app so the status bar never owns windows or business logic).
@MainActor
public final class StatusBarController: NSObject, NSMenuDelegate {
    /// Everything the menu can trigger. Defaults are no-ops; the app wires real closures.
    public struct Actions {
        public var openHistory: () -> Void
        public var openSnippets: () -> Void
        public var toggleRecording: () -> Void
        public var clearHistory: () -> Void
        public var openSnippetManager: () -> Void
        public var openPreferences: () -> Void
        public var reconcile: () -> Void
        public var dismissConflicts: () -> Void
        public var quit: () -> Void

        public init(
            openHistory: @escaping () -> Void = {},
            openSnippets: @escaping () -> Void = {},
            toggleRecording: @escaping () -> Void = {},
            clearHistory: @escaping () -> Void = {},
            openSnippetManager: @escaping () -> Void = {},
            openPreferences: @escaping () -> Void = {},
            reconcile: @escaping () -> Void = {},
            dismissConflicts: @escaping () -> Void = {},
            quit: @escaping () -> Void = {}
        ) {
            self.openHistory = openHistory
            self.openSnippets = openSnippets
            self.toggleRecording = toggleRecording
            self.clearHistory = clearHistory
            self.openSnippetManager = openSnippetManager
            self.openPreferences = openPreferences
            self.reconcile = reconcile
            self.dismissConflicts = dismissConflicts
            self.quit = quit
        }
    }

    public struct IconState: Equatable, Sendable {
        public var isRecordingPaused = false
        public var hasSyncConflict = false

        public init(isRecordingPaused: Bool = false, hasSyncConflict: Bool = false) {
            self.isRecordingPaused = isRecordingPaused
            self.hasSyncConflict = hasSyncConflict
        }
    }

    /// Status bar icons are 18×18 pt; the drawing fits a 16 pt grid with 1 pt margins.
    public static let iconSize = NSSize(width: 18, height: 18)

    private let preferences: LocalPreferencesStore?
    private let store: FoldclipStore?
    private var actions: Actions
    private var statusItem: NSStatusItem?
    private let menu = NSMenu()
    /// Closure per menu item, indexed by `NSMenuItem.tag`.
    private var handlers: [() -> Void] = []
    private var renderedState: IconState?

    public private(set) var isInstalled = false

    public init(preferences: LocalPreferencesStore?, store: FoldclipStore?, actions: Actions = Actions()) {
        self.preferences = preferences
        self.store = store
        self.actions = actions
        super.init()
    }

    /// Creates the status item. Idempotent.
    public func install() {
        guard statusItem == nil else { return }
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        if let button = item.button {
            button.imagePosition = .imageOnly
            button.imageScaling = .scaleProportionallyDown
        }
        menu.delegate = self
        item.menu = menu
        statusItem = item
        isInstalled = true
        observeState()
        renderIcon()
    }

    public func remove() {
        guard let item = statusItem else { return }
        NSStatusBar.system.removeStatusItem(item)
        statusItem = nil
        isInstalled = false
    }

    public func updateActions(_ actions: Actions) {
        self.actions = actions
    }

    /// Opens the menu as if the icon was clicked.
    public func show() {
        statusItem?.button?.performClick(nil)
    }

    // MARK: - Icon state

    private var iconState: IconState {
        IconState(
            isRecordingPaused: preferences?.preferences.recordingPaused ?? false,
            hasSyncConflict: !(store?.snippetConflicts.isEmpty ?? true)
        )
    }

    private func observeState() {
        withObservationTracking {
            _ = preferences?.preferences.recordingPaused
            _ = store?.snippetConflicts
        } onChange: { [weak self] in
            Task { @MainActor in
                guard let self else { return }
                self.renderIcon()
                self.observeState()
            }
        }
    }

    private func renderIcon() {
        let state = iconState
        guard state != renderedState else { return }
        renderedState = state
        guard let button = statusItem?.button else { return }
        button.image = Self.iconImage(for: state)
        button.toolTip = switch (state.isRecordingPaused, state.hasSyncConflict) {
        case (false, false): "Foldclip"
        case (true, false): "Foldclip — Recording paused"
        case (false, true): "Foldclip — Sync conflict"
        case (true, true): "Foldclip — Recording paused, sync conflict"
        }
    }

    // MARK: - Menu

    public func menuNeedsUpdate(_ menu: NSMenu) {
        menu.items.forEach { menu.removeItem($0) }
        handlers = []
        let hotkeys = preferences?.preferences.hotkeys
        let paused = preferences?.preferences.recordingPaused ?? false
        let conflicts = store?.snippetConflicts ?? []

        menu.addItem(item(actions.openHistory, "Open Clipboard History", hotkeys?.openHistory))
        menu.addItem(item(actions.openSnippets, "Open Snippet List", hotkeys?.openSnippets))
        menu.addItem(.separator())
        menu.addItem(item(actions.toggleRecording, paused ? "Resume Recording" : "Pause Recording", hotkeys?.toggleRecording))
        menu.addItem(item(actions.clearHistory, "Clear History…", hotkeys?.clearHistory))
        if !conflicts.isEmpty {
            menu.addItem(.separator())
            menu.addItem(item(actions.openSnippetManager, "Sync Conflicts (\(conflicts.count))…", nil))
            menu.addItem(item(actions.dismissConflicts, "Dismiss Conflict Notice", nil))
        }
        menu.addItem(.separator())
        menu.addItem(item(actions.openSnippetManager, "Open Snippet Manager…", nil))
        menu.addItem(item(actions.reconcile, "Reconcile Now", nil))
        menu.addItem(item(actions.openPreferences, "Preferences…", nil, keyEquivalent: ",", modifierMask: .command))
        menu.addItem(.separator())
        menu.addItem(item(actions.quit, "Quit Foldclip", nil, keyEquivalent: "q", modifierMask: .command))
    }

    private func item(
        _ action: @escaping () -> Void,
        _ title: String,
        _ shortcut: HotkeyShortcut?,
        keyEquivalent: String = "",
        modifierMask: NSEvent.ModifierFlags = []
    ) -> NSMenuItem {
        let menuItem = NSMenuItem(
            title: title,
            action: #selector(runAction(_:)),
            keyEquivalent: shortcut?.keyEquivalent ?? keyEquivalent
        )
        menuItem.keyEquivalentModifierMask = shortcut.map { $0.keyEquivalentModifierMask } ?? modifierMask
        menuItem.target = self
        menuItem.tag = handlers.count
        handlers.append(action)
        return menuItem
    }

    @objc private func runAction(_ sender: NSMenuItem) {
        guard handlers.indices.contains(sender.tag) else { return }
        handlers[sender.tag]()
    }

    // MARK: - Icon drawing

    /// Monochrome template: page with a folded corner and a paperclip; paused = 40 % alpha with
    /// a slash; sync conflict = filled dot at the top-right corner.
    public static func iconImage(for state: IconState) -> NSImage {
        let image = NSImage(size: iconSize, flipped: false) { _ in
            guard let context = NSGraphicsContext.current?.cgContext else { return false }
            let bodyAlpha: CGFloat = state.isRecordingPaused ? 0.4 : 1

            // Page.
            let page = NSBezierPath(roundedRect: NSRect(x: 2.5, y: 2.5, width: 13, height: 13), xRadius: 1.5, yRadius: 1.5)
            page.lineWidth = 1.5
            page.lineJoinStyle = .round
            context.setAlpha(bodyAlpha)
            NSColor.black.setStroke()
            page.stroke()

            // Paperclip, tilted 45°.
            let clip = NSBezierPath()
            clip.move(to: NSPoint(x: 2.2, y: 5.0))
            clip.line(to: NSPoint(x: 2.2, y: -4.0))
            clip.appendArc(withCenter: NSPoint(x: 0, y: -4.0), radius: 2.2, startAngle: 0, endAngle: 180, clockwise: true)
            clip.line(to: NSPoint(x: -2.2, y: 5.0))
            clip.appendArc(withCenter: NSPoint(x: -0.55, y: 5.0), radius: 1.65, startAngle: 180, endAngle: 0, clockwise: true)
            clip.line(to: NSPoint(x: 1.1, y: -1.5))
            let transform = NSAffineTransform()
            transform.translateX(by: 10.5, yBy: 7.0)
            transform.rotate(byDegrees: -45)
            transform.scale(by: 0.65)
            clip.transform(using: transform as AffineTransform)
            clip.lineWidth = 1.3
            clip.lineCapStyle = .round
            clip.lineJoinStyle = .round
            // Halo keeps the clip readable where it crosses the page outline.
            context.setBlendMode(.clear)
            clip.lineWidth = 3.2
            clip.stroke()
            context.setBlendMode(.normal)
            NSColor.black.setStroke()
            clip.lineWidth = 1.3
            clip.stroke()

            // Folded corner: clear the top-right triangle, then stroke the flap.
            let corner = NSBezierPath()
            corner.move(to: NSPoint(x: 10.5, y: 16.5))
            corner.line(to: NSPoint(x: 16.5, y: 16.5))
            corner.line(to: NSPoint(x: 16.5, y: 10.5))
            corner.close()
            context.setBlendMode(.clear)
            corner.fill()
            context.setBlendMode(.normal)
            let flap = NSBezierPath()
            flap.move(to: NSPoint(x: 11, y: 15.5))
            flap.line(to: NSPoint(x: 11, y: 11))
            flap.line(to: NSPoint(x: 15.5, y: 11))
            flap.lineJoinStyle = .round
            flap.lineWidth = 1.3
            NSColor.black.setStroke()
            flap.stroke()
            context.setAlpha(1)

            if state.isRecordingPaused {
                let slash = NSBezierPath()
                slash.move(to: NSPoint(x: 1.5, y: 16.5))
                slash.line(to: NSPoint(x: 16.5, y: 1.5))
                slash.lineCapStyle = .round
                context.setBlendMode(.clear)
                slash.lineWidth = 3.6
                slash.stroke()
                context.setBlendMode(.normal)
                NSColor.black.setStroke()
                slash.lineWidth = 1.6
                slash.stroke()
            }
            if state.hasSyncConflict {
                let badge = NSBezierPath(ovalIn: NSRect(x: 13, y: 13, width: 5, height: 5))
                NSColor.black.setFill()
                badge.fill()
            }
            return true
        }
        image.isTemplate = true
        return image
    }
}
