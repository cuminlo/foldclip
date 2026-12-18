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

    /// Overlay panels are positioned from `PanelPositioner`'s clamped frames; prevent AppKit
    /// from re-constraining them against physical screens (also keeps layout tests independent
    /// of the host display).
    override func constrainFrameRect(_ frameRect: NSRect, to screen: NSScreen?) -> NSRect {
        frameRect
    }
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
    /// Screens used to constrain programmatic frame changes. When set, frames are clamped with
    /// the injected screens so they match `PanelPositioner` instead of AppKit's physical screens.
    var screenProvider: (@MainActor () -> [PanelScreen])?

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

    override func constrainFrameRect(_ frameRect: NSRect, to screen: NSScreen?) -> NSRect {
        guard let screens = screenProvider?(), !screens.isEmpty else {
            return super.constrainFrameRect(frameRect, to: screen)
        }
        let target = PanelPositioner.screen(forFrame: frameRect, in: screens) ?? screens[0]
        return PanelPositioner.clamp(frameRect, to: target.visibleFrame)
    }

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
    public typealias FadeOutAnimator = @MainActor (NSPanel, TimeInterval, @escaping @MainActor @Sendable () -> Void) -> Void

    public init(animateFadeOut: FadeOutAnimator? = nil) {
        self.animateFadeOut = animateFadeOut ?? Self.defaultFadeOutAnimator
    }
    private static let height: CGFloat = 32
    private static let bottomInset: CGFloat = 24
    private static let visibleDuration = Duration.seconds(2.2)
    /// Toasts with an action stay longer so the user can read the text and click the button.
    private static let actionableDuration = Duration.seconds(6)
    private static let defaultFadeOutAnimator: FadeOutAnimator = { panel, duration, completion in
        NSAnimationContext.runAnimationGroup({ context in
            context.duration = duration
            panel.animator().alphaValue = 0
        }) {
            Task { @MainActor in
                completion()
            }
        }
    }

    /// Invoked on the main actor when the toast's action button is clicked.
    public var performAction: (@MainActor (ToastAction) -> Void)?
    public var isVisible: Bool { panel?.isVisible ?? false }

    private let animateFadeOut: FadeOutAnimator
    private var panel: NonKeyPanel?
    private var label: NSTextField?
    private var button: NSButton?
    private var currentAction: ToastAction?
    private var dismissTask: Task<Void, Never>?
    private var presentationGeneration: UInt64 = 0

    public func show(_ message: ToastMessage, anchor: CGRect?, mouseLocation: CGPoint?, screens: [PanelScreen]) {
        let (panel, label, button) = ensurePanel()
        label.stringValue = message.text
        label.sizeToFit()
        var actionWidth: CGFloat = 0
        if let action = message.action {
            button.title = action.title
            button.sizeToFit()
            button.isHidden = false
            actionWidth = button.frame.width + FoldclipTheme.Spacing.lg
        } else {
            button.isHidden = true
        }
        currentAction = message.action
        let width = max(label.frame.width + actionWidth + FoldclipTheme.Spacing.md * 2, 120)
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
        presentationGeneration &+= 1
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
            try? await Task.sleep(for: message.action == nil ? Self.visibleDuration : Self.actionableDuration)
            guard !Task.isCancelled else { return }
            self?.dismiss()
        }
    }

    @objc private func actionClicked(_ sender: NSButton) {
        guard let currentAction else { return }
        dismiss()
        performAction?(currentAction)
    }

    public func dismiss() {
        dismissTask?.cancel()
        currentAction = nil
        guard let panel, panel.isVisible else { return }
        let generation = presentationGeneration
        animateFadeOut(panel, 0.2) { [weak self, weak panel] in
            guard let self, let panel, self.presentationGeneration == generation else { return }
            panel.orderOut(nil)
        }
    }

    private func ensurePanel() -> (NonKeyPanel, NSTextField, NSButton) {
        if let panel, let label, let button { return (panel, label, button) }
        let panel = NonKeyPanel(contentRect: NSRect(x: 0, y: 0, width: 120, height: Self.height))
        let effect = AdaptiveBorderEffectView(frame: NSRect(x: 0, y: 0, width: 120, height: Self.height))
        effect.material = .hudWindow
        effect.state = .active
        effect.blendingMode = .behindWindow
        let label = NSTextField(labelWithString: "")
        label.font = .systemFont(ofSize: 13, weight: .medium)
        label.textColor = .labelColor
        label.lineBreakMode = .byTruncatingTail
        let button = ToastActionButton(title: "", target: self, action: #selector(actionClicked(_:)))
        button.bezelStyle = .rounded
        button.controlSize = .small
        button.contentTintColor = .controlAccentColor
        button.isHidden = true
        let stack = NSStackView(views: [label, button])
        stack.orientation = .horizontal
        stack.spacing = FoldclipTheme.Spacing.lg
        stack.translatesAutoresizingMaskIntoConstraints = false
        effect.addSubview(stack)
        NSLayoutConstraint.activate([
            stack.centerXAnchor.constraint(equalTo: effect.centerXAnchor),
            stack.centerYAnchor.constraint(equalTo: effect.centerYAnchor),
            stack.leadingAnchor.constraint(greaterThanOrEqualTo: effect.leadingAnchor, constant: FoldclipTheme.Spacing.md),
            stack.trailingAnchor.constraint(lessThanOrEqualTo: effect.trailingAnchor, constant: -FoldclipTheme.Spacing.md),
        ])
        panel.contentView = effect
        self.panel = panel
        self.label = label
        self.button = button
        return (panel, label, button)
    }
}

/// Toast button that also accepts the first click: the toast never becomes key, so without this
/// AppKit would swallow a click made while another application is active.
private final class ToastActionButton: NSButton {
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool {
        true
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
        /// Opens **Snippet Management**; the app wires it to the same singleton the menu bar
        /// 「管理片段…」item opens. Default is a no-op so test fixtures need no change.
        public var openSnippetManagement: () -> Void = {}
        /// Hands a URL to its default handler; toast actions use it to open System Settings.
        public var openURL: (URL) -> Void = { NSWorkspace.shared.open($0) }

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
    /// Writable so the app can attach window-bound actions after the panel exists.
    public var dependencies: Dependencies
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
        self.toast.performAction = { [weak self] action in self?.perform(action) }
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

    var previewIsTruncated: Bool {
        preview.isTruncated
    }

    var previewFailureText: String? {
        preview.failureText
    }

    var previewFileEntries: [FilePreviewEntry]? {
        preview.fileEntries
    }

    var previewIsLoading: Bool {
        preview.isLoading
    }

    var previewController: PreviewPopoverController {
        preview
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
        let signpost = PerfSignposts.beginPanelOpen()
        defer { PerfSignposts.endPanelOpen(signpost) }
        let panel = ensurePanel()
        pointerLocationAtShow = dependencies.mouseLocation.mouseLocation
        hasPointerMovedSinceShow = false
        if let runningApplication = dependencies.frontmostApplication.frontmostRunningApplication {
            dependencies.focusRestorer.rememberFrontmostRunningApplication(runningApplication)
        } else {
            dependencies.focusRestorer.rememberFrontmostApplication(dependencies.frontmostApplication.frontmostApplication)
        }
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
        panel.screenProvider = { [weak self] in self?.dependencies.screens.panelScreens ?? [] }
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

    /// `nil` clears the rect, so a control that leaves the header stops blocking window drags.
    func setInteractiveHeaderRect(_ rect: CGRect?, for key: String) {
        interactiveHeaderRects[key] = rect
    }

    /// `nil` clears the rect when the row leaves the list.
    func setGroupHeaderRect(_ rect: CGRect?, for rowID: String) {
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
            _ = dependencies.store.enabledSnippetGroups
            _ = dependencies.store.enabledSnippetSummaries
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
        state.apply(
            snippetGroups: dependencies.store.enabledSnippetGroups,
            snippets: dependencies.store.enabledSnippetSummaries
        )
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

    /// Entry point for the header's「管理片段…」button (Snippet page only).
    public func openSnippetManagement() {
        dependencies.openSnippetManagement()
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
            case .showNotice(let message):
                showNotice(ToastMessage(message))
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
            showNotice(ToastMessage(FoldclipStore.userFacingErrorMessage(for: error)))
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
        let isFile = request.filePaths?.isEmpty == false
        if let message = notice(
            for: outcome,
            clipboardOnly: clipboardOnly,
            isImage: request.imagePNGData != nil,
            isFile: isFile
        ) {
            showNotice(message)
        }
    }

    /// Loads the content only now (explicit paste), never for list display.
    private func pasteRequest(for selection: PanelSelection) throws -> AutoPasteRequest {
        switch selection {
        case .clip(let relativePath):
            guard let clip = state.clip(forRelativePath: relativePath) else {
                throw CocoaError(.fileNoSuchFile)
            }
            switch clip.kind {
            case .image:
                return AutoPasteRequest(
                    text: "",
                    sourceRelativePath: relativePath,
                    isHistoryClip: clip.zone == .history,
                    imagePNGData: try dependencies.store.clipImage(relativePath: relativePath)
                )
            case .file:
                let paths = try dependencies.store.clipFilePaths(relativePath: relativePath)
                return AutoPasteRequest(
                    text: paths.joined(separator: "\n"),
                    sourceRelativePath: relativePath,
                    isHistoryClip: clip.zone == .history,
                    filePaths: paths
                )
            case .text:
                return AutoPasteRequest(
                    text: try dependencies.store.clipText(relativePath: relativePath),
                    sourceRelativePath: relativePath,
                    isHistoryClip: clip.zone == .history
                )
            }
        case .snippet(let relativePath):
            let body = dependencies.store.snippets.first { $0.summary.relativePath == relativePath }?.body
                ?? (try? dependencies.store.clipText(relativePath: relativePath))
                ?? ""
            return AutoPasteRequest(text: body, sourceRelativePath: nil, isHistoryClip: false)
        }
    }

    /// The toast for a paste outcome: an Auto-Paste notice keeps its action; a clipboard-only
    /// confirm just states what was copied.
    func notice(for outcome: AutoPasteOutcome, clipboardOnly: Bool, isImage: Bool, isFile: Bool) -> ToastMessage? {
        if let notice = outcome.notice {
            return notice.toast
        }
        guard clipboardOnly else { return nil }
        if isFile { return "已复制文件路径" }
        return isImage ? "已复制图片" : "已复制为纯文本"
    }

    private func togglePin(relativePath: String) {
        guard let clip = state.clip(forRelativePath: relativePath) else { return }
        if clip.kind == .file {
            showNotice("文件条目仅存本机，不支持置顶")
            return
        }
        do {
            if clip.zone == .pinned {
                try dependencies.store.unpin(relativePath: relativePath)
                dependencies.store.refresh()
                syncStore()
                showNotice("已取消置顶")
            } else {
                try dependencies.store.pin(relativePath: relativePath)
                dependencies.store.refresh()
                syncStore()
                showNotice("已置顶")
            }
        } catch {
            showNotice(ToastMessage(FoldclipStore.userFacingErrorMessage(for: error)))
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
            showNotice("已删除")
        } catch {
            showNotice(ToastMessage(FoldclipStore.userFacingErrorMessage(for: error)))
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

    /// Non-blocking toast under the panel (or at the mouse when the panel is hidden); a message
    /// that carries an action also shows its button, which runs `perform(_:)`.
    public func showNotice(_ message: ToastMessage) {
        let anchor = panel?.frame
        toast.show(message, anchor: anchor, mouseLocation: dependencies.mouseLocation.mouseLocation, screens: dependencies.screens.panelScreens)
    }

    /// Performs a toast action;「打开系统设置…」opens the Accessibility privacy pane.
    func perform(_ action: ToastAction) {
        switch action {
        case .openAccessibilitySettings:
            dependencies.openURL(PreferencesViewModel.accessibilitySettingsURL)
        }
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
            showNotice("已转存为片段")
        } catch {
            showNotice(ToastMessage(FoldclipStore.userFacingErrorMessage(for: error)))
        }
    }

    private func resolveSnippetGroupID() throws -> String {
        let groups = dependencies.store.enabledSnippetGroups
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
            scheduleHoverPreviewCloseIfNeeded()
            scheduleFlyoutCloseIfNeeded()
            return
        }
        guard unlockHoverIfPointerMoved() else { return }
        if state.isFlyoutOpen {
            // Pointer interaction takes over a keyboard-opened flyout so moving onto another
            // row closes it through the normal grace period.
            flyoutTriggeredByPointer = true
        }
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
            scheduleFlyoutCloseIfNeeded()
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
            scheduleHoverPreviewCloseIfNeeded()
            scheduleFlyoutCloseIfNeeded()
        }
    }

    func setPointerInsidePreview(_ inside: Bool) {
        isPointerInPreview = inside
        if inside {
            cancelPreviewTimers(open: false, close: true)
            cancelFlyoutTimers(expand: false, close: true)
        } else {
            scheduleHoverPreviewCloseIfNeeded()
            scheduleFlyoutCloseIfNeeded()
        }
    }

    func hoverFlyout(index: Int, isHovering: Bool) {
        guard isHovering, state.flyoutRows.indices.contains(index) else {
            // Ignore stale exit events after another flyout row already gained hover.
            guard hoveredFlyoutIndex == index else { return }
            hoveredFlyoutIndex = nil
            cancelPreviewTimers(open: true, close: false)
            scheduleHoverPreviewCloseIfNeeded()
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

    private func unlockHoverIfPointerMoved() -> Bool {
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
        guard previewSource != .explicit else { return }
        cancelPreviewTimers()
        let delay = (preview.isShown && previewSource == .hover)
            ? Self.hoverPreviewSwitchDelay
            : Self.hoverPreviewOpenDelay
        cancelPreviewOpen = dependencies.scheduleDelay(delay) { [weak self] in
            guard let self, self.isShown, self.previewSource != .explicit else { return }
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

    private func scheduleHoverPreviewCloseIfNeeded() {
        guard preview.isShown,
              previewSource == .hover,
              !isPointerInPreview,
              !isHoveringPreviewableRow
        else { return }
        scheduleHoverPreviewCloseAfterGrace()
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
        isPointerInPreview = false
        preview.dismiss()
    }

    private func scheduleFlyoutCloseIfNeeded() {
        guard flyoutTriggeredByPointer,
              state.isFlyoutOpen,
              !isPointerInFlyout,
              !isPointerInPreview,
              !isHoveringActiveFlyoutHeader
        else { return }
        scheduleFlyoutCloseAfterGrace()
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

    /// Menu entry point for "Clear History"; always asks first.
    public func clearHistoryWithConfirmation() {
        let panel = ensurePanel()
        if !isShown {
            show(mode: .history)
        }
        let alert = NSAlert()
        alert.alertStyle = .warning
        alert.messageText = "确定清空全部历史条目？"
        alert.informativeText = "包含仅存本机的文件条目，并会同步删除到所有设备。置顶条目与片段将保留，此操作无法撤销。"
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
            showNotice("历史已清空")
        } catch {
            showNotice(ToastMessage(FoldclipStore.userFacingErrorMessage(for: error)))
        }
    }
}
