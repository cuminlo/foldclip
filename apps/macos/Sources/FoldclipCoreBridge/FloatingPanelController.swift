import AppKit
import Observation
import QuartzCore
import SwiftUI

// MARK: - Panels

/// Panel that never takes key status (toast, preview).
class NonKeyPanel: NSPanel {
    init(contentRect: NSRect, styleMask: NSWindow.StyleMask = [.nonactivatingPanel, .borderless]) {
        super.init(contentRect: contentRect, styleMask: styleMask, backing: .buffered, defer: false)
        isReleasedWhenClosed = false
        hidesOnDeactivate = false
        level = .floating
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient]
        backgroundColor = .clear
        isOpaque = false
        hasShadow = true
        animationBehavior = .none
    }

    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }
}

/// Floating list panel: `.nonactivatingPanel`, so it takes keyboard input without activating
/// Foldclip; the frontmost application keeps its focus for the paste that follows.
final class FloatingPanel: NSPanel {
    static let dragThreshold: CGFloat = 3

    /// Called when another window or application takes key status.
    var onResignKey: (() -> Void)?
    /// Called after a user-initiated window drag changes the panel's origin.
    var onUserDidDrag: ((CGPoint) -> Void)?
    /// Regions in `contentView` coordinates (e.g. search box capsule, mode toggle) that own mouse tracking.
    var interactiveContentRects: () -> [CGRect] = { [] }

    private var pendingDragMouseDown: NSEvent?

    init(contentRect: NSRect) {
        super.init(
            contentRect: contentRect,
            styleMask: [.nonactivatingPanel, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        isReleasedWhenClosed = false
        hidesOnDeactivate = false
        level = .floating
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient]
        backgroundColor = .clear
        isOpaque = false
        hasShadow = true
        isMovable = true
        isMovableByWindowBackground = false
        animationBehavior = .none
        for button in [NSWindow.ButtonType.closeButton, .miniaturizeButton, .zoomButton] {
            standardWindowButton(button)?.isHidden = true
        }
    }

    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }

    override func resignKey() {
        cancelPendingDrag()
        super.resignKey()
        onResignKey?()
    }

    func cancelPendingDrag() {
        pendingDragMouseDown = nil
    }

    override func sendEvent(_ event: NSEvent) {
        switch event.type {
        case .leftMouseDown:
            let hitView = contentView?.hitTest(event.locationInWindow)
            let contentPoint = contentView?.convert(event.locationInWindow, from: nil) ?? event.locationInWindow
            if !Self.blocksWindowDrag(hitView: hitView, contentPoint: contentPoint, interactiveRects: interactiveContentRects()) {
                pendingDragMouseDown = event
                return
            }
            cancelPendingDrag()
            super.sendEvent(event)
        case .leftMouseDragged:
            if let mouseDown = pendingDragMouseDown {
                if Self.shouldStartWindowDrag(from: mouseDown.locationInWindow, to: event.locationInWindow) {
                    pendingDragMouseDown = nil
                    let originBeforeDrag = frame.origin
                    performDrag(with: mouseDown)
                    if frame.origin != originBeforeDrag {
                        onUserDidDrag?(frame.origin)
                    }
                }
                return
            }
            super.sendEvent(event)
        case .leftMouseUp:
            if let mouseDown = pendingDragMouseDown {
                pendingDragMouseDown = nil
                super.sendEvent(mouseDown)
            }
            super.sendEvent(event)
        default:
            super.sendEvent(event)
        }
    }

    static func blocksWindowDrag(hitView: NSView?, contentPoint: CGPoint, interactiveRects: [CGRect]) -> Bool {
        if interactiveRects.contains(where: { $0.contains(contentPoint) }) {
            return true
        }
        return viewBlocksWindowDrag(hitView)
    }

    /// Blocks dragging inside editable/selectable text inputs, scrollbars, and AppKit controls so
    /// search text selection, scrolling, and native controls keep their normal mouse handling.
    static func viewBlocksWindowDrag(_ view: NSView?) -> Bool {
        var current = view
        while let node = current {
            if node is NSTextView || node is NSScroller {
                return true
            }
            if let textField = node as? NSTextField {
                return textField.isEditable || textField.isSelectable
            }
            if node is NSControl {
                return true
            }
            current = node.superview
        }
        return false
    }

    static func shouldStartWindowDrag(from startPoint: CGPoint, to currentPoint: CGPoint) -> Bool {
        let dx = currentPoint.x - startPoint.x
        let dy = currentPoint.y - startPoint.y
        return dx * dx + dy * dy >= dragThreshold * dragThreshold
    }
}

// MARK: - Helpers

func configureRoundedPanelLayer(_ view: NSView, cornerRadius: CGFloat = FoldclipTheme.Radius.panel) {
    view.wantsLayer = true
    view.layer?.cornerRadius = cornerRadius
    view.layer?.cornerCurve = .continuous
    view.layer?.masksToBounds = true
}

// MARK: - Toast

private final class AdaptiveBorderEffectView: NSVisualEffectView {
    private let cornerRadius: CGFloat

    init(frame frameRect: NSRect, cornerRadius: CGFloat = FoldclipTheme.Radius.panel) {
        self.cornerRadius = cornerRadius
        super.init(frame: frameRect)
        configureLayer()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        updateAdaptiveBorder()
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        updateAdaptiveBorder()
    }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        updateAdaptiveBorder()
    }

    private func configureLayer() {
        configureRoundedPanelLayer(self, cornerRadius: cornerRadius)
        updateAdaptiveBorder()
    }

    private func updateAdaptiveBorder() {
        let isDark = effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        let scale = window?.backingScaleFactor ?? NSScreen.main?.backingScaleFactor ?? 2.0
        layer?.borderWidth = FoldclipTheme.Border.onePixel(for: scale)
        layer?.borderColor = FoldclipTheme.Border.adaptiveStrokeCGColor(isDark: isDark)
    }
}

/// Brief non-blocking message at the bottom of the screen (degraded paste, deletions…).
@MainActor
public final class ToastController {
    public init() {}
    private static let height: CGFloat = 32
    private static let bottomInset: CGFloat = 24
    private static let visibleDuration = Duration.seconds(2.2)

    private var panel: NonKeyPanel?
    private var label: NSTextField?
    private var dismissTask: Task<Void, Never>?

    public func show(_ message: String, anchor: CGRect?, mouseLocation: CGPoint?, screens: [PanelScreen]) {
        let (panel, label) = ensurePanel()
        label.stringValue = message
        label.sizeToFit()
        let width = max(label.frame.width + FoldclipTheme.Spacing.md * 2, 120)
        let anchorPoint = anchor.map { CGPoint(x: $0.midX, y: $0.minY) }
        let screen = screens.first { screen in
            anchorPoint.map(screen.contains) ?? false
        } ?? mouseLocation.flatMap { point in screens.first { $0.contains(point) } } ?? screens.first
        let visible = screen?.visibleFrame ?? CGRect(x: 0, y: 0, width: 1440, height: 900)
        let frame = CGRect(
            x: visible.midX - width / 2,
            y: visible.minY + Self.bottomInset,
            width: width,
            height: Self.height
        )
        panel.setFrame(frame, display: false)
        dismissTask?.cancel()
        if !panel.isVisible {
            panel.alphaValue = 0
            panel.orderFrontRegardless()
        }
        NSAnimationContext.runAnimationGroup { context in
            context.duration = 0.12
            panel.animator().alphaValue = 1
        }
        dismissTask = Task { [weak self] in
            try? await Task.sleep(for: Self.visibleDuration)
            guard !Task.isCancelled else { return }
            self?.dismiss()
        }
    }

    public func dismiss() {
        dismissTask?.cancel()
        guard let panel, panel.isVisible else { return }
        NSAnimationContext.runAnimationGroup({ context in
            context.duration = 0.2
            panel.animator().alphaValue = 0
        }) {
            panel.orderOut(nil)
        }
    }

    private func ensurePanel() -> (NonKeyPanel, NSTextField) {
        if let panel, let label { return (panel, label) }
        let panel = NonKeyPanel(contentRect: NSRect(x: 0, y: 0, width: 120, height: Self.height))
        let effect = AdaptiveBorderEffectView(frame: NSRect(x: 0, y: 0, width: 120, height: Self.height))
        effect.material = .hudWindow
        effect.state = .active
        effect.blendingMode = .behindWindow
        let label = NSTextField(labelWithString: "")
        label.font = .systemFont(ofSize: 13, weight: .medium)
        label.textColor = .labelColor
        label.alignment = .center
        label.lineBreakMode = .byTruncatingTail
        label.translatesAutoresizingMaskIntoConstraints = false
        effect.addSubview(label)
        NSLayoutConstraint.activate([
            label.centerXAnchor.constraint(equalTo: effect.centerXAnchor),
            label.centerYAnchor.constraint(equalTo: effect.centerYAnchor),
            label.leadingAnchor.constraint(greaterThanOrEqualTo: effect.leadingAnchor, constant: FoldclipTheme.Spacing.md),
            label.trailingAnchor.constraint(lessThanOrEqualTo: effect.trailingAnchor, constant: -FoldclipTheme.Spacing.md),
        ])
        panel.contentView = effect
        self.panel = panel
        self.label = label
        return (panel, label)
    }
}

// MARK: - Preview

/// Side preview for one clip / snippet. The only place that loads full text or the original
/// image (`load_clip_text` / `load_clip_image`); everything is released on close.
@MainActor
@Observable
public final class PreviewPopoverController {
    public static let size = NSSize(width: 340, height: 480)
    private static let gap: CGFloat = 8

    public private(set) var text: String?
    public private(set) var image: NSImage?
    public private(set) var failureText: String?
    public private(set) var isShown = false
    var onHoverChange: ((Bool) -> Void)?

    private var panel: NonKeyPanel?
    private var shownKey: String?

    var panelFrame: CGRect? {
        panel?.frame
    }

    /// Shows (or re-targets) the preview next to `anchor`.
    public func show(
        _ selection: PanelSelection,
        kind: ClipKind?,
        store: FoldclipStore,
        beside anchor: NSWindow,
        flyout: FlyoutPlacement? = nil,
        screens: [PanelScreen]
    ) {
        let key = String(describing: selection)
        if shownKey != key {
            load(selection, kind: kind, store: store)
            shownKey = key
        }
        let panel = ensurePanel()
        panel.setFrame(Self.frame(beside: anchor.frame, flyout: flyout, screens: screens), display: false)
        if !isShown {
            panel.alphaValue = 0
            panel.orderFrontRegardless()
            NSAnimationContext.runAnimationGroup { context in
                context.duration = 0.12
                panel.animator().alphaValue = 1
            }
        }
        isShown = true
    }

    /// Repositions an already-visible preview beside `anchorFrame`.
    public func updatePosition(beside anchorFrame: CGRect, flyout: FlyoutPlacement? = nil, screens: [PanelScreen]) {
        guard isShown, let panel else { return }
        let target = Self.frame(beside: anchorFrame, flyout: flyout, screens: screens)
        if panel.frame != target {
            panel.setFrame(target, display: true)
        }
    }

    /// Closes the preview and drops the loaded content.
    public func dismiss() {
        guard isShown else { return }
        panel?.orderOut(nil)
        isShown = false
        text = nil
        image = nil
        failureText = nil
        shownKey = nil
    }

    private func load(_ selection: PanelSelection, kind: ClipKind?, store: FoldclipStore) {
        text = nil
        image = nil
        failureText = nil
        switch selection {
        case .clip(let relativePath):
            if kind == .image {
                do {
                    let data = try store.clipImage(relativePath: relativePath)
                    if let decoded = NSImage(data: data) {
                        image = decoded
                    } else {
                        failureText = "无法解码该图片。"
                    }
                } catch {
                    failureText = FoldclipStore.userFacingErrorMessage(for: error)
                }
            } else {
                do {
                    text = try store.clipText(relativePath: relativePath)
                } catch {
                    failureText = FoldclipStore.userFacingErrorMessage(for: error)
                }
            }
        case .snippet(let relativePath):
            if let body = store.snippets.first(where: { $0.summary.relativePath == relativePath })?.body {
                text = body
            } else {
                text = (try? store.clipText(relativePath: relativePath)) ?? ""
            }
        }
    }

    /// Right of the anchor, or left when there is no room; top-aligned, clamped to the display.
    static func frame(beside anchor: CGRect, flyout: FlyoutPlacement? = nil, screens: [PanelScreen]) -> CGRect {
        if let flyout {
            return PanelPositioner.previewFrame(size: size, beside: anchor, flyout: flyout, screens: screens, gap: gap)
        }
        return PanelPositioner.previewFrame(size: size, beside: anchor, screens: screens, gap: gap)
    }

    private func ensurePanel() -> NonKeyPanel {
        if let panel { return panel }
        let panel = NonKeyPanel(contentRect: NSRect(origin: .zero, size: Self.size))
        let hosting = NSHostingView(rootView: PreviewPopoverView(controller: self))
        hosting.frame = NSRect(origin: .zero, size: Self.size)
        configureRoundedPanelLayer(hosting)
        panel.contentView = hosting
        self.panel = panel
        return panel
    }
}

struct PreviewPopoverView: View {
    private static let imageCornerRadius = FoldclipTheme.Radius.inner(
        outer: FoldclipTheme.Radius.panel,
        padding: FoldclipTheme.Spacing.sm
    )

    let controller: PreviewPopoverController
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        ScrollView {
            if let image = controller.image {
                Image(nsImage: image)
                    .resizable()
                    .scaledToFit()
                    .adaptiveImageOutline(cornerRadius: Self.imageCornerRadius)
                    .padding(FoldclipTheme.Spacing.sm)
            } else if let text = controller.text {
                Text(text)
                    .font(.system(.callout, design: .monospaced))
                    .foregroundStyle(.primary)
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(FoldclipTheme.Spacing.md)
            } else {
                Text(controller.failureText ?? "暂无可预览内容")
                    .foregroundStyle(FoldclipTheme.Contrast.secondaryTextColor(isSelected: false, for: colorScheme))
                    .padding(FoldclipTheme.Spacing.md)
            }
        }
        .floatingPanelSurface()
        .onHover { hovering in
            controller.onHoverChange?(hovering)
        }
    }
}

// MARK: - Panel controller

@MainActor
public final class FloatingPanelController {
    public typealias CancelHandle = @MainActor () -> Void
    public typealias DelayScheduler = @MainActor (Duration, @escaping @MainActor () -> Void) -> CancelHandle

    public struct Dependencies {
        public var store: FoldclipStore
        public var preferences: LocalPreferencesStore
        public var autoPaste: any AutoPasteControlling
        public var frontmostApplication: any FrontmostApplicationProviding
        public var focusRestorer: any FrontmostApplicationRestoring
        public var screens: any PanelScreenProviding = NSScreenProvider()
        public var mouseLocation: any MouseLocationProviding = EventMouseLocationProvider()
        public var textCursor: (any TextCursorLocating)? = AccessibilityTextCursorLocator()
        public var scheduleDelay: DelayScheduler = FloatingPanelController.liveDelayScheduler

        public init(
            store: FoldclipStore,
            preferences: LocalPreferencesStore,
            autoPaste: any AutoPasteControlling,
            frontmostApplication: any FrontmostApplicationProviding,
            focusRestorer: any FrontmostApplicationRestoring
        ) {
            self.store = store
            self.preferences = preferences
            self.autoPaste = autoPaste
            self.frontmostApplication = frontmostApplication
            self.focusRestorer = focusRestorer
        }
    }

    public static let panelSize = NSSize(width: 420, height: 480)
    /// Hover delay before a group header opens its flyout.
    static let hoverFlyoutOpenDelay = Duration.milliseconds(180)
    /// Grace window while the pointer moves diagonally from a group header into the flyout.
    static let flyoutCloseGraceDelay = Duration.milliseconds(240)
    /// Hover delay before a clip/snippet row opens the side preview.
    static let hoverPreviewOpenDelay = Duration.milliseconds(200)
    /// Debounce delay when switching hovered rows while a hover preview is already open.
    static let hoverPreviewSwitchDelay = Duration.milliseconds(80)
    /// Grace window while moving from a row into the preview popover (or out before auto-closing).
    static let previewCloseGraceDelay = Duration.milliseconds(240)
    private static let fallbackHeaderTopOffset: CGFloat = 40
    private static let animationDuration = 0.12
    private static let appearShift: CGFloat = 10

    @MainActor
    private static func liveDelayScheduler(
        _ duration: Duration,
        _ action: @escaping @MainActor () -> Void
    ) -> CancelHandle {
        let task = Task { @MainActor in
            try? await Task.sleep(for: duration)
            guard !Task.isCancelled else { return }
            action()
        }
        return { task.cancel() }
    }

    public let state: PanelNavigationState
    public let dependencies: Dependencies
    /// Text field contents owned by the SwiftUI view (search, Snippet save form).
    public let draft = PanelViewDraft()
    public private(set) var isShown = false

    private enum PreviewSource {
        case hover
        case explicit
    }

    private enum HoverPreviewTarget: Equatable {
        case mainList(index: Int, rowID: String)
        case flyout(index: Int, rowID: String)

        var owner: PanelFocusTarget {
            switch self {
            case .mainList: return .mainList
            case .flyout: return .flyout
            }
        }
    }

    private let toast: ToastController
    private let preview: PreviewPopoverController
    private let flyout: GroupFlyoutController
    private var panel: FloatingPanel?
    nonisolated(unsafe) private var keyMonitor: Any?
    nonisolated(unsafe) private var scrollWheelMonitor: Any?
    nonisolated(unsafe) private var moveObserver: NSObjectProtocol?
    nonisolated(unsafe) private var scrollObserver: NSObjectProtocol?
    private var isSearchFocused = false
    private var hoveredRowIndex: Int?
    private var hoveredFlyoutIndex: Int?
    private var isPointerInFlyout = false
    private var isPointerInPreview = false
    private var flyoutTriggeredByPointer = false
    private var cancelFlyoutOpen: CancelHandle?
    private var cancelFlyoutClose: CancelHandle?
    private var previewSource: PreviewSource?
    private var previewOwner: PanelFocusTarget?
    private var cancelPreviewOpen: CancelHandle?
    private var cancelPreviewClose: CancelHandle?
    private var pointerLocationAtShow: CGPoint?
    private var hasPointerMovedSinceShow = false
    private var interactiveHeaderRects: [String: CGRect] = [:]
    private var groupHeaderRects: [String: CGRect] = [:]
    private var lastSyncedFlyoutGroup: ActiveFlyoutGroup?

    public init(
        state: PanelNavigationState,
        dependencies: Dependencies,
        toast: ToastController? = nil,
        preview: PreviewPopoverController? = nil
    ) {
        self.state = state
        self.dependencies = dependencies
        self.toast = toast ?? ToastController()
        self.preview = preview ?? PreviewPopoverController()
        self.flyout = GroupFlyoutController()
        self.preview.onHoverChange = { [weak self] inside in
            self?.setPointerInsidePreview(inside)
        }
        state.plainNumberKeySelectionEnabled = dependencies.preferences.preferences.plainNumberKeySelectionEnabled
        observeStore()
        observePreferences()
        observeState()
    }

    deinit {
        if let moveObserver {
            NotificationCenter.default.removeObserver(moveObserver)
        }
        if let scrollObserver {
            NotificationCenter.default.removeObserver(scrollObserver)
        }
        if let keyMonitor {
            NSEvent.removeMonitor(keyMonitor)
        }
        if let scrollWheelMonitor {
            NSEvent.removeMonitor(scrollWheelMonitor)
        }
    }

    var panelFrame: CGRect? {
        panel?.frame
    }

    var previewFrame: CGRect? {
        preview.panelFrame
    }

    var isPreviewShown: Bool {
        preview.isShown
    }

    var previewText: String? {
        preview.text
    }

    var previewImage: NSImage? {
        preview.image
    }

    var isFlyoutShown: Bool {
        flyout.isShown
    }

    var flyoutFrame: CGRect? {
        flyout.panelFrame
    }

    var flyoutPlacement: FlyoutPlacement? {
        flyout.currentPlacement
    }

    // MARK: - Presentation

    /// Shows the panel (or switches its mode when already visible) and focuses the search field.
    public func show(mode: PanelMode = .history) {
        let panel = ensurePanel()
        pointerLocationAtShow = dependencies.mouseLocation.mouseLocation
        hasPointerMovedSinceShow = false
        dependencies.focusRestorer.rememberFrontmostApplication(dependencies.frontmostApplication.frontmostApplication)
        syncStore()
        if isShown {
            switchMode(mode)
        } else {
            state.prepareForDisplay(mode: mode)
        }
        let frame = positionedFrame()
        if isShown {
            panel.setFrame(frame, display: true, animate: true)
            panel.makeKey()
            syncFlyoutWindow()
            if preview.isShown {
                preview.updatePosition(
                    beside: frame,
                    flyout: flyout.isShown ? flyout.currentPlacement : nil,
                    screens: dependencies.screens.panelScreens
                )
            }
        } else {
            isShown = true
            panel.setFrame(frame.offsetBy(dx: 0, dy: -Self.appearShift), display: false)
            panel.alphaValue = 0
            panel.orderFrontRegardless()
            panel.makeKey()
            NSAnimationContext.runAnimationGroup { context in
                context.duration = Self.animationDuration
                context.timingFunction = CAMediaTimingFunction(name: .easeOut)
                panel.animator().alphaValue = 1
                panel.animator().setFrame(frame, display: true)
            }
            dependencies.store.notePanelShown()
        }
    }

    /// Hides the panel; `restoreFocus` hands keyboard focus back to the application that was
    /// frontmost before the panel opened. Paste paths restore it through `AutoPasteService`.
    public func hide(restoreFocus: Bool) {
        guard isShown, let panel else { return }
        isShown = false
        panel.cancelPendingDrag()
        cancelFlyoutTimers()
        cancelPreviewTimers()
        hoveredRowIndex = nil
        hoveredFlyoutIndex = nil
        isPointerInFlyout = false
        isPointerInPreview = false
        flyoutTriggeredByPointer = false
        pointerLocationAtShow = nil
        hasPointerMovedSinceShow = false
        lastSyncedFlyoutGroup = nil
        flyout.dismiss()
        dismissPreview()
        dependencies.store.notePanelHidden()
        if restoreFocus {
            _ = dependencies.focusRestorer.restoreFrontmostApplication()
        }
        NSAnimationContext.runAnimationGroup({ context in
            context.duration = 0.1
            panel.animator().alphaValue = 0
        }) { [weak panel, weak self] in
            Task { @MainActor in
                guard let panel, self?.isShown != true else { return }
                panel.orderOut(nil)
            }
        }
    }

    public func toggle(mode: PanelMode = .history) {
        if isShown {
            hide(restoreFocus: true)
        } else {
            show(mode: mode)
        }
    }

    private func positionedFrame() -> NSRect {
        let screens = dependencies.screens.panelScreens
        let prefs = dependencies.preferences.preferences
        let cursor = prefs.panelPositionMode == .followCursor
            ? dependencies.textCursor?.textCursorRect()
            : nil
        return PanelPositioner.panelFrame(
            size: Self.panelSize,
            mode: prefs.panelPositionMode,
            textCursor: cursor,
            mouseLocation: dependencies.mouseLocation.mouseLocation,
            screens: screens,
            lastOrigin: prefs.lastPanelOrigin?.cgPoint
        )
    }

    private func ensurePanel() -> FloatingPanel {
        if let panel { return panel }
        let panel = FloatingPanel(contentRect: NSRect(origin: .zero, size: Self.panelSize))
        let hosting = NSHostingView(rootView: FloatingPanelView(controller: self))
        configureRoundedPanelLayer(hosting)
        panel.contentView = hosting
        panel.onResignKey = { [weak self] in
            // Focus went elsewhere by itself: do not steal it back.
            self?.hide(restoreFocus: false)
        }
        panel.onUserDidDrag = { [weak self] origin in
            self?.recordUserDraggedOrigin(origin)
        }
        panel.interactiveContentRects = { [weak self] in
            guard let self else { return [] }
            return Array(self.interactiveHeaderRects.values)
        }
        moveObserver = NotificationCenter.default.addObserver(
            forName: NSWindow.didMoveNotification,
            object: panel,
            queue: nil
        ) { [weak self] _ in
            MainActor.assumeIsolated {
                self?.handlePanelDidMove()
            }
        }
        self.panel = panel
        installEventMonitors()
        return panel
    }

    func setInteractiveHeaderRect(_ rect: CGRect, for key: String) {
        interactiveHeaderRects[key] = rect
    }

    func setGroupHeaderRect(_ rect: CGRect, for rowID: String) {
        let changed = groupHeaderRects[rowID] != rect
        groupHeaderRects[rowID] = rect
        if changed, isShown, state.activeFlyoutGroup?.headerRowID == rowID {
            syncFlyoutWindow()
        }
    }

    func movePanel(to frame: CGRect) {
        panel?.setFrame(frame, display: true)
    }

    func handlePanelDidMove() {
        guard isShown, let panel else { return }
        if state.isFlyoutOpen, let activeGroup = state.activeFlyoutGroup {
            presentOrUpdateFlyout(for: activeGroup, panelFrame: panel.frame)
        }
        if preview.isShown {
            preview.updatePosition(
                beside: panel.frame,
                flyout: flyout.isShown ? flyout.currentPlacement : nil,
                screens: dependencies.screens.panelScreens
            )
        }
    }

    func recordUserDraggedOrigin(_ origin: CGPoint) {
        guard dependencies.preferences.preferences.panelPositionMode == .rememberLastPosition else { return }
        dependencies.preferences.setLastPanelOrigin(PanelOrigin(origin))
    }

    private func installEventMonitors() {
        keyMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
            guard let self, let panel = self.panel, event.window === panel else { return event }
            return self.handleKeyEvent(event)
        }
        scrollWheelMonitor = NSEvent.addLocalMonitorForEvents(matching: .scrollWheel) { [weak self] event in
            guard let self, let panel = self.panel, event.window === panel else { return event }
            self.handleMainListScroll()
            return event
        }
        scrollObserver = NotificationCenter.default.addObserver(
            forName: NSScrollView.willStartLiveScrollNotification,
            object: nil,
            queue: nil
        ) { [weak self] notification in
            MainActor.assumeIsolated {
                guard let self,
                      let scrollView = notification.object as? NSScrollView,
                      scrollView.window === self.panel
                else { return }
                self.handleMainListScroll()
            }
        }
    }

    // MARK: - Store / preferences sync

    private func observeStore() {
        withObservationTracking {
            _ = dependencies.store.overview
            _ = dependencies.store.snippetGroups
            _ = dependencies.store.snippets
        } onChange: { [weak self] in
            Task { @MainActor in
                guard let self else { return }
                self.syncStore()
                self.observeStore()
            }
        }
    }

    private func observePreferences() {
        withObservationTracking {
            _ = dependencies.preferences.preferences.plainNumberKeySelectionEnabled
        } onChange: { [weak self] in
            Task { @MainActor in
                guard let self else { return }
                self.state.plainNumberKeySelectionEnabled = self.dependencies.preferences.preferences.plainNumberKeySelectionEnabled
                self.observePreferences()
            }
        }
    }

    private func observeState() {
        withObservationTracking {
            _ = state.activeFlyoutGroup
            _ = state.flyoutRows
        } onChange: { [weak self] in
            Task { @MainActor in
                guard let self else { return }
                self.syncFlyoutWindow()
                self.observeState()
            }
        }
    }

    /// Pushes the latest summaries into the navigation state (summary-level only).
    public func syncStore() {
        if let overview = dependencies.store.overview {
            state.apply(overview: overview)
        }
        state.apply(snippetGroups: dependencies.store.snippetGroups, snippets: dependencies.store.snippets.map(\.summary))
        if isShown {
            syncFlyoutWindow()
        }
    }

    func setSearchText(_ text: String) {
        guard text != state.searchText else { return }
        cancelPreviewTimers()
        dismissHoverPreview()
        state.setSearchText(text)
        if state.isSearching {
            cancelFlyoutTimers()
        }
        syncFlyoutWindow()
    }

    func switchMode(_ mode: PanelMode) {
        guard mode != state.mode else { return }
        cancelPreviewTimers()
        dismissPreview()
        state.switchMode(mode)
        cancelFlyoutTimers()
        syncFlyoutWindow()
    }

    func handleMainListScroll() {
        cancelPreviewTimers()
        dismissHoverPreview()
        cancelFlyoutTimers()
        guard state.activeFlyoutGroup != nil || flyout.isShown else { return }
        state.closeFlyout(selectingHeader: false)
        syncFlyoutWindow()
    }

    // MARK: - Keyboard

    func setSearchFocused(_ focused: Bool) {
        isSearchFocused = focused
    }

    static func hasMarkedText(in responder: NSResponder?) -> Bool {
        guard let client = responder as? any NSTextInputClient else { return false }
        return client.hasMarkedText()
    }

    private func handleKeyEvent(_ event: NSEvent) -> NSEvent? {
        let hasMarkedText = Self.hasMarkedText(in: panel?.firstResponder)
        if hasMarkedText {
            return event
        }
        // The "Save as Snippet" form owns Return and text editing; Esc is routed here.
        if state.pendingSnippetSave != nil {
            if PanelKeyTranslator.key(for: event, context: .typing) == .escape {
                state.cancelSnippetSave()
                return nil
            }
            return event
        }
        let context = PanelKeyContext(
            searchFocused: isSearchFocused,
            searchTextEmpty: !state.isSearching,
            plainNumberKeysEnabled: state.plainNumberKeySelectionEnabled,
            hasMarkedText: hasMarkedText
        )
        guard let key = PanelKeyTranslator.key(for: event, context: context) else { return event }
        handleKey(key)
        return nil
    }

    func handleKey(_ key: PanelKey) {
        cancelFlyoutTimers()
        flyoutTriggeredByPointer = false
        let effects = state.handle(key)
        switch key {
        case .up, .down:
            cancelPreviewTimers()
            if previewSource == .hover {
                dismissPreview()
            } else if previewSource == .explicit {
                syncExplicitPreviewToActiveRow()
            }
        case .tab:
            cancelPreviewTimers()
            dismissPreview()
        case .escape:
            cancelPreviewTimers()
            dismissHoverPreview()
        case .space:
            cancelPreviewTimers()
            if effects.isEmpty && previewSource == .explicit {
                dismissPreview()
            }
        default:
            break
        }
        perform(effects)
    }

    // MARK: - Effects

    func perform(_ effects: [PanelEffect]) {
        for effect in effects {
            switch effect {
            case .paste(let selection, let clipboardOnly):
                paste(selection, clipboardOnly: clipboardOnly)
            case .togglePin(let relativePath):
                togglePin(relativePath: relativePath)
            case .delete(let selection):
                delete(selection)
            case .preview(let selection):
                cancelPreviewTimers()
                if preview.isShown && previewSource == .explicit {
                    dismissPreview()
                } else {
                    previewSource = .explicit
                    previewOwner = state.focusTarget
                    showPreview(for: selection)
                }
            case .closePanel:
                hide(restoreFocus: true)
            }
        }
        syncFlyoutWindow()
    }

    private func paste(_ selection: PanelSelection, clipboardOnly: Bool) {
        let request: AutoPasteRequest
        do {
            request = try pasteRequest(for: selection)
        } catch {
            notify(FoldclipStore.userFacingErrorMessage(for: error))
            return
        }
        // The panel must be gone before the previous application is reactivated for ⌘V.
        hide(restoreFocus: false)
        let outcome = clipboardOnly
            ? dependencies.autoPaste.fillClipboardOnly(request)
            : dependencies.autoPaste.autoPaste(request)
        if outcome.promotedRelativePath != nil {
            dependencies.store.refresh()
        }
        if let message = notice(for: outcome, clipboardOnly: clipboardOnly, isImage: request.imagePNGData != nil) {
            notify(message)
        }
    }

    /// Loads the content only now (explicit paste), never for list display.
    private func pasteRequest(for selection: PanelSelection) throws -> AutoPasteRequest {
        switch selection {
        case .clip(let relativePath):
            guard let clip = state.clip(forRelativePath: relativePath) else {
                throw CocoaError(.fileNoSuchFile)
            }
            if clip.kind == .image {
                return AutoPasteRequest(
                    text: "",
                    sourceRelativePath: relativePath,
                    isHistoryClip: clip.zone == .history,
                    imagePNGData: try dependencies.store.clipImage(relativePath: relativePath)
                )
            }
            return AutoPasteRequest(
                text: try dependencies.store.clipText(relativePath: relativePath),
                sourceRelativePath: relativePath,
                isHistoryClip: clip.zone == .history
            )
        case .snippet(let relativePath):
            let body = dependencies.store.snippets.first { $0.summary.relativePath == relativePath }?.body
                ?? (try? dependencies.store.clipText(relativePath: relativePath))
                ?? ""
            return AutoPasteRequest(text: body, sourceRelativePath: nil, isHistoryClip: false)
        }
    }

    private func notice(for outcome: AutoPasteOutcome, clipboardOnly: Bool, isImage: Bool) -> String? {
        if let notice = outcome.notice {
            switch notice {
            case .accessibilityNotGranted:
                return "已复制 — 请在「系统设置 › 隐私与安全性 › 辅助功能」中允许 Foldclip 以启用自动粘贴"
            case .autoPasteDisabled, .noFrontmostApplication:
                return "已复制到剪贴板"
            case .pasteDispatchFailed:
                return "已复制 — 请按 ⌘V 粘贴"
            }
        }
        guard clipboardOnly else { return nil }
        return isImage ? "已复制图片" : "已复制为纯文本"
    }

    private func togglePin(relativePath: String) {
        guard let clip = state.clip(forRelativePath: relativePath) else { return }
        do {
            if clip.zone == .pinned {
                try dependencies.store.unpin(relativePath: relativePath)
                dependencies.store.refresh()
                syncStore()
                notify("已取消置顶")
            } else {
                try dependencies.store.pin(relativePath: relativePath)
                dependencies.store.refresh()
                syncStore()
                notify("已置顶")
            }
        } catch {
            notify(FoldclipStore.userFacingErrorMessage(for: error))
        }
    }

    private func delete(_ selection: PanelSelection) {
        do {
            switch selection {
            case .clip(let relativePath):
                try dependencies.store.delete(relativePath: relativePath)
            case .snippet(let relativePath):
                try dependencies.store.deleteSnippet(relativePath: relativePath)
            }
            dependencies.store.refresh()
            syncStore()
            dismissPreview()
            notify("已删除")
        } catch {
            notify(FoldclipStore.userFacingErrorMessage(for: error))
        }
    }

    private func showPreview(for row: PanelRow) {
        guard let selection = state.selection(for: row) else { return }
        showPreview(for: selection, kind: row.clip?.kind)
    }

    private func showPreview(for selection: PanelSelection) {
        guard let row = state.row(for: selection) else { return }
        showPreview(for: selection, kind: row.clip?.kind)
    }

    private func showPreview(for selection: PanelSelection, kind: ClipKind?) {
        guard let panel else { return }
        preview.show(
            selection,
            kind: kind,
            store: dependencies.store,
            beside: panel,
            flyout: flyout.isShown ? flyout.currentPlacement : nil,
            screens: dependencies.screens.panelScreens
        )
    }

    /// Non-blocking toast under the panel (or at the mouse when the panel is hidden).
    public func showNotice(_ message: String) {
        notify(message)
    }

    private func notify(_ message: String) {
        let anchor = panel?.frame
        toast.show(message, anchor: anchor, mouseLocation: dependencies.mouseLocation.mouseLocation, screens: dependencies.screens.panelScreens)
    }

    // MARK: - Snippet save

    /// Creates the Snippet from the pending form and closes it.
    public func submitSnippetSave() {
        guard let clip = state.pendingSnippetSave else { return }
        let title = state.snippetSaveTitle.trimmingCharacters(in: .whitespacesAndNewlines)
        let resolvedTitle = title.isEmpty ? PanelNavigationState.suggestedTitle(for: clip) : title
        let body = (try? dependencies.store.clipText(relativePath: clip.relativePath)) ?? clip.previewText
        do {
            let groupId = try resolveSnippetGroupID()
            _ = try dependencies.store.createSnippet(
                CreateSnippetRequest(groupId: groupId, title: resolvedTitle, body: body, order: nil, enabled: true)
            )
            state.cancelSnippetSave()
            notify("已转存为片段")
        } catch {
            notify(FoldclipStore.userFacingErrorMessage(for: error))
        }
    }

    private func resolveSnippetGroupID() throws -> String {
        let groups = dependencies.store.snippetGroups
        if let id = state.snippetSaveGroupID, groups.contains(where: { $0.id == id }) {
            return id
        }
        if let existing = groups.first(where: { $0.id == PanelNavigationState.defaultGroupID }) ?? groups.first {
            return existing.id
        }
        return try dependencies.store.createSnippetGroup(
            CreateSnippetGroupRequest(name: PanelNavigationState.defaultCreatedGroupName, order: nil, enabled: true)
        ).id
    }

    // MARK: - Mouse & Flyout

    /// Single click on a main row pastes clips/snippets immediately, or opens a group header's
    /// side flyout immediately.
    func click(index: Int) {
        cancelFlyoutTimers()
        cancelPreviewTimers()
        guard state.rows.indices.contains(index) else { return }
        let row = state.rows[index]
        if row.isGroupHeader {
            dismissHoverPreview()
            flyoutTriggeredByPointer = true
            openGroupHeader(index, focusFlyout: false)
            return
        }

        if state.isFlyoutOpen {
            state.closeFlyout(selectingHeader: false)
            syncFlyoutWindow()
        }

        state.select(index: index, focusMainList: true)
        if let selection = state.selection(for: row) {
            perform([.paste(selection, clipboardOnly: false)])
        }
    }

    func openGroupHeader(_ index: Int, focusFlyout: Bool) {
        guard state.openGroup(at: index, focusFlyout: focusFlyout) else { return }
        state.select(index: index)
        syncFlyoutWindow()
    }

    func activate(index: Int) {
        state.select(index: index)
        guard let row = state.selectedRow else { return }
        if row.isGroupHeader {
            flyoutTriggeredByPointer = true
            openGroupHeader(index, focusFlyout: false)
        } else if let selection = state.selection(for: row) {
            perform([.paste(selection, clipboardOnly: false)])
        }
    }

    /// Hover on main list rows: highlights immediately without auto-scrolling; group headers open
    /// the flyout after 180 ms and clear hover preview; previewable rows auto-open preview after
    /// 200 ms (or 80 ms when switching). Stationary pointer at `show()` is ignored until moved.
    func hover(index: Int, isHovering: Bool) {
        guard isHovering, state.rows.indices.contains(index) else {
            // SwiftUI can deliver `onHover(false)` for the previous row after `onHover(true)` for the next row.
            guard hoveredRowIndex == index else { return }
            cancelFlyoutTimers(expand: true, close: false)
            hoveredRowIndex = nil
            cancelPreviewTimers(open: true, close: false)
            if preview.isShown && previewSource == .hover && !isPointerInPreview && !isHoveringPreviewableRow {
                scheduleHoverPreviewCloseAfterGrace()
            }
            if flyoutTriggeredByPointer && state.isFlyoutOpen && !isPointerInFlyout && !isPointerInPreview {
                scheduleFlyoutCloseAfterGrace()
            }
            return
        }
        guard consumePointerMovementIfNeeded() else { return }
        cancelFlyoutTimers(expand: true, close: false)
        hoveredRowIndex = index
        state.select(index: index, focusMainList: true)
        let row = state.rows[index]
        if row.isGroupHeader {
            cancelPreviewTimers()
            dismissHoverPreview()
            cancelFlyoutTimers(expand: false, close: true)
            cancelFlyoutOpen = dependencies.scheduleDelay(Self.hoverFlyoutOpenDelay) { [weak self] in
                guard let self, self.isShown else { return }
                self.flyoutTriggeredByPointer = true
                self.openGroupHeader(index, focusFlyout: false)
            }
        } else {
            if flyoutTriggeredByPointer && state.isFlyoutOpen && !isPointerInFlyout && !isPointerInPreview {
                scheduleFlyoutCloseAfterGrace()
            }
            if row.isPreviewable {
                scheduleHoverPreview(for: .mainList(index: index, rowID: row.id))
            }
        }
    }

    func setPointerInsideFlyout(_ inside: Bool) {
        isPointerInFlyout = inside
        if inside {
            flyoutTriggeredByPointer = true
            cancelFlyoutTimers()
        } else {
            hoveredFlyoutIndex = nil
            cancelPreviewTimers(open: true, close: false)
            if preview.isShown && previewSource == .hover && !isPointerInPreview && !isHoveringPreviewableRow {
                scheduleHoverPreviewCloseAfterGrace()
            }
            if flyoutTriggeredByPointer && state.isFlyoutOpen && !isHoveringActiveFlyoutHeader && !isPointerInPreview {
                scheduleFlyoutCloseAfterGrace()
            }
        }
    }

    func setPointerInsidePreview(_ inside: Bool) {
        isPointerInPreview = inside
        if inside {
            cancelPreviewTimers(open: false, close: true)
            cancelFlyoutTimers(expand: false, close: true)
        } else {
            if preview.isShown && previewSource == .hover && !isHoveringPreviewableRow {
                scheduleHoverPreviewCloseAfterGrace()
            }
            if flyoutTriggeredByPointer && state.isFlyoutOpen && !isPointerInFlyout && !isHoveringActiveFlyoutHeader {
                scheduleFlyoutCloseAfterGrace()
            }
        }
    }

    func hoverFlyout(index: Int, isHovering: Bool) {
        guard isHovering, state.flyoutRows.indices.contains(index) else {
            // Ignore stale exit events after another flyout row already gained hover.
            guard hoveredFlyoutIndex == index else { return }
            hoveredFlyoutIndex = nil
            cancelPreviewTimers(open: true, close: false)
            if preview.isShown && previewSource == .hover && !isPointerInPreview && !isHoveringPreviewableRow {
                scheduleHoverPreviewCloseAfterGrace()
            }
            return
        }
        isPointerInFlyout = true
        flyoutTriggeredByPointer = true
        cancelFlyoutTimers()
        hoveredFlyoutIndex = index
        state.selectFlyout(index: index, focusFlyout: true)
        let row = state.flyoutRows[index]
        if row.isPreviewable {
            scheduleHoverPreview(for: .flyout(index: index, rowID: row.id))
        }
    }

    func clickFlyout(index: Int) {
        cancelFlyoutTimers()
        cancelPreviewTimers()
        guard state.flyoutRows.indices.contains(index) else { return }
        state.selectFlyout(index: index, focusFlyout: true)
        let row = state.flyoutRows[index]
        if let selection = state.selection(for: row) {
            perform([.paste(selection, clipboardOnly: false)])
        }
    }

    private func consumePointerMovementIfNeeded() -> Bool {
        if hasPointerMovedSinceShow {
            return true
        }
        guard let initial = pointerLocationAtShow else {
            return true
        }
        if dependencies.mouseLocation.mouseLocation != initial {
            hasPointerMovedSinceShow = true
            return true
        }
        return false
    }

    private var isHoveringActiveFlyoutHeader: Bool {
        guard let hovered = hoveredRowIndex, state.rows.indices.contains(hovered) else { return false }
        return state.rows[hovered].id == state.activeFlyoutGroup?.headerRowID
    }

    private var isHoveringPreviewableRow: Bool {
        if let flyoutIndex = hoveredFlyoutIndex,
           state.flyoutRows.indices.contains(flyoutIndex),
           state.flyoutRows[flyoutIndex].isPreviewable
        {
            return true
        }
        if let rowIndex = hoveredRowIndex,
           state.rows.indices.contains(rowIndex),
           state.rows[rowIndex].isPreviewable
        {
            return true
        }
        return false
    }

    private func cancelFlyoutTimers(expand: Bool = true, close: Bool = true) {
        if expand {
            cancelFlyoutOpen?()
            cancelFlyoutOpen = nil
        }
        if close {
            cancelFlyoutClose?()
            cancelFlyoutClose = nil
        }
    }

    private func cancelPreviewTimers(open: Bool = true, close: Bool = true) {
        if open {
            cancelPreviewOpen?()
            cancelPreviewOpen = nil
        }
        if close {
            cancelPreviewClose?()
            cancelPreviewClose = nil
        }
    }

    private func scheduleHoverPreview(for target: HoverPreviewTarget) {
        cancelPreviewTimers()
        let delay = (preview.isShown && previewSource == .hover)
            ? Self.hoverPreviewSwitchDelay
            : Self.hoverPreviewOpenDelay
        cancelPreviewOpen = dependencies.scheduleDelay(delay) { [weak self] in
            guard let self, self.isShown else { return }
            guard let row = self.currentHoverPreviewRow(matching: target) else { return }
            self.previewSource = .hover
            self.previewOwner = target.owner
            self.showPreview(for: row)
        }
    }

    private func currentHoverPreviewRow(matching target: HoverPreviewTarget) -> PanelRow? {
        switch target {
        case .mainList(let index, let rowID):
            guard hoveredRowIndex == index,
                  state.rows.indices.contains(index),
                  state.rows[index].id == rowID,
                  state.rows[index].isPreviewable
            else { return nil }
            return state.rows[index]
        case .flyout(let index, let rowID):
            guard hoveredFlyoutIndex == index,
                  state.flyoutRows.indices.contains(index),
                  state.flyoutRows[index].id == rowID,
                  state.flyoutRows[index].isPreviewable
            else { return nil }
            return state.flyoutRows[index]
        }
    }

    private func scheduleHoverPreviewCloseAfterGrace() {
        cancelPreviewTimers(open: false, close: true)
        cancelPreviewClose = dependencies.scheduleDelay(Self.previewCloseGraceDelay) { [weak self] in
            guard let self,
                  self.isShown,
                  self.previewSource == .hover,
                  !self.isPointerInPreview,
                  !self.isHoveringPreviewableRow
            else { return }
            self.dismissPreview()
        }
    }

    private func syncExplicitPreviewToActiveRow() {
        guard let row = state.activeRow, row.isPreviewable, let selection = state.selection(for: row) else {
            dismissPreview()
            return
        }
        previewSource = .explicit
        previewOwner = state.focusTarget
        showPreview(for: selection, kind: row.clip?.kind)
    }

    private func dismissHoverPreview() {
        cancelPreviewTimers()
        guard previewSource == .hover else { return }
        dismissPreview()
    }

    private func dismissPreview() {
        cancelPreviewTimers()
        previewSource = nil
        previewOwner = nil
        preview.dismiss()
    }

    private func scheduleFlyoutCloseAfterGrace() {
        cancelFlyoutTimers(expand: false, close: true)
        cancelFlyoutClose = dependencies.scheduleDelay(Self.flyoutCloseGraceDelay) { [weak self] in
            guard let self,
                  self.isShown,
                  self.flyoutTriggeredByPointer,
                  !self.isPointerInFlyout,
                  !self.isPointerInPreview,
                  !self.isHoveringActiveFlyoutHeader
            else { return }
            self.state.closeFlyout(selectingHeader: false)
            self.syncFlyoutWindow()
        }
    }

    private func syncFlyoutWindow() {
        guard isShown, let panel, let activeGroup = state.activeFlyoutGroup, !state.flyoutRows.isEmpty else {
            let wasOpen = flyout.isShown || lastSyncedFlyoutGroup != nil
            flyout.dismiss()
            lastSyncedFlyoutGroup = nil
            hoveredFlyoutIndex = nil
            isPointerInFlyout = false
            cancelFlyoutTimers(expand: false, close: true)
            if wasOpen && preview.isShown {
                if previewOwner == .flyout {
                    dismissPreview()
                } else if let panelFrame = panel?.frame {
                    preview.updatePosition(beside: panelFrame, flyout: nil, screens: dependencies.screens.panelScreens)
                }
            }
            return
        }
        if lastSyncedFlyoutGroup != activeGroup, preview.isShown {
            dismissPreview()
        }
        presentOrUpdateFlyout(for: activeGroup, panelFrame: panel.frame)
        lastSyncedFlyoutGroup = activeGroup
    }

    private func presentOrUpdateFlyout(for activeGroup: ActiveFlyoutGroup, panelFrame: CGRect) {
        let placement = computeFlyoutPlacement(for: activeGroup, panelFrame: panelFrame)
        if flyout.isShown {
            flyout.updatePosition(placement)
        } else {
            flyout.show(placement: placement, controller: self)
        }
    }

    private func computeFlyoutPlacement(for activeGroup: ActiveFlyoutGroup, panelFrame: CGRect) -> FlyoutPlacement {
        let preferredSize = GroupFlyoutController.preferredSize(itemCount: state.flyoutRows.count)
        let anchorRowRect: CGRect
        if let localRect = groupHeaderRects[activeGroup.headerRowID] {
            anchorRowRect = CGRect(
                x: panelFrame.minX + localRect.minX,
                y: panelFrame.maxY - localRect.maxY,
                width: localRect.width,
                height: localRect.height
            )
        } else {
            anchorRowRect = CGRect(
                x: panelFrame.minX,
                y: panelFrame.maxY - Self.fallbackHeaderTopOffset - PanelRowView.rowHeight,
                width: panelFrame.width,
                height: PanelRowView.rowHeight
            )
        }
        return PanelPositioner.flyoutPlacement(
            preferredSize: preferredSize,
            anchorRowRect: anchorRowRect,
            beside: panelFrame,
            screens: dependencies.screens.panelScreens
        )
    }

    // MARK: - Clear history

    /// Hotkey / menu entry point for "Clear History": asks first unless configured to skip.
    public func clearHistoryWithConfirmation() {
        let preferences = dependencies.preferences.preferences
        if preferences.skipClearHistoryConfirmation {
            clearHistory()
            return
        }
        let panel = ensurePanel()
        if !isShown {
            show(mode: .history)
        }
        let alert = NSAlert()
        alert.alertStyle = .warning
        alert.messageText = "确定清空全部历史条目？"
        alert.informativeText = "置顶条目与片段将保留，此操作无法撤销。"
        alert.addButton(withTitle: "清空")
        alert.addButton(withTitle: "取消")
        alert.beginSheetModal(for: panel) { [weak self] response in
            guard response == .alertFirstButtonReturn else { return }
            self?.clearHistory()
        }
    }

    private func clearHistory() {
        do {
            _ = try dependencies.store.clearHistory()
            notify("历史已清空")
        } catch {
            notify(FoldclipStore.userFacingErrorMessage(for: error))
        }
    }
}
