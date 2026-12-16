import AppKit
import Observation
import SwiftUI

public struct TruncatedPreviewText: Equatable, Sendable {
    public let text: String
    public let isTruncated: Bool

    public init(text: String, isTruncated: Bool) {
        self.text = text
        self.isTruncated = isTruncated
    }
}

public struct FilePreviewEntry: Equatable, Hashable, Sendable {
    public let path: String
    public let name: String
    public let byteSize: UInt64?
    public let isDirectory: Bool
    public let exists: Bool

    public init(path: String, name: String, byteSize: UInt64?, isDirectory: Bool, exists: Bool) {
        self.path = path
        self.name = name
        self.byteSize = byteSize
        self.isDirectory = isDirectory
        self.exists = exists
    }
}

public enum PreviewLoadOutcome {
    case text(String, isTruncated: Bool)
    case image(NSImage)
    case files([FilePreviewEntry])
    case failure(String)
}

public struct PreviewContentLoader: Sendable {
    public typealias CancelHandle = @MainActor () -> Void
    public typealias LoadHandler = @MainActor @Sendable (
        PanelSelection,
        ClipKind?,
        FoldclipStore,
        @escaping @MainActor (PreviewLoadOutcome) -> Void
    ) -> CancelHandle

    private let handler: LoadHandler

    public init(_ handler: @escaping LoadHandler) {
        self.handler = handler
    }

    @MainActor
    func load(
        _ selection: PanelSelection,
        kind: ClipKind?,
        store: FoldclipStore,
        completion: @escaping @MainActor (PreviewLoadOutcome) -> Void
    ) -> CancelHandle {
        handler(selection, kind, store, completion)
    }

    public static let live = PreviewContentLoader { selection, kind, store, completion in
        switch selection {
        case .snippet(let relativePath):
            if let body = store.snippetBody(forRelativePath: relativePath)
                ?? store.snippets.first(where: { $0.summary.relativePath == relativePath })?.body
            {
                let truncated = PreviewPopoverController.truncatePreviewText(body)
                completion(.text(truncated.text, isTruncated: truncated.isTruncated))
                return {}
            }
            let engine: CoreEngine
            do {
                engine = try store.engineForBackgroundRead()
            } catch {
                completion(.failure(FoldclipStore.userFacingErrorMessage(for: error)))
                return {}
            }
            let task = Task.detached(priority: .userInitiated) {
                guard !Task.isCancelled else { return }
                let rawText = (try? engine.loadClipText(relativePath: relativePath)) ?? ""
                guard !Task.isCancelled else { return }
                let truncated = PreviewPopoverController.truncatePreviewText(rawText)
                await MainActor.run {
                    guard !Task.isCancelled else { return }
                    completion(.text(truncated.text, isTruncated: truncated.isTruncated))
                }
            }
            return { task.cancel() }

        case .clip(let relativePath):
            let engine: CoreEngine
            do {
                engine = try store.engineForBackgroundRead()
            } catch {
                completion(.failure(FoldclipStore.userFacingErrorMessage(for: error)))
                return {}
            }
            if kind == .file {
                let task = Task.detached(priority: .userInitiated) {
                    guard !Task.isCancelled else { return }
                    do {
                        let paths = try engine.loadClipFilePaths(relativePath: relativePath)
                        guard !Task.isCancelled else { return }
                        let entries = PreviewPopoverController.inspectFileMetadata(paths: paths)
                        guard !Task.isCancelled else { return }
                        await MainActor.run {
                            guard !Task.isCancelled else { return }
                            completion(.files(entries))
                        }
                    } catch {
                        guard !Task.isCancelled else { return }
                        let message = FoldclipStore.userFacingErrorMessage(for: error)
                        await MainActor.run {
                            guard !Task.isCancelled else { return }
                            completion(.failure(message))
                        }
                    }
                }
                return { task.cancel() }
            }
            if kind == .image {
                let cachedData = store.cachedClipImageData(relativePath: relativePath)
                let wasCached = cachedData != nil
                let storeBox = WeakStoreBox(store)
                let task = Task.detached(priority: .userInitiated) {
                    guard !Task.isCancelled else { return }
                    do {
                        let data = try cachedData ?? engine.loadClipImage(relativePath: relativePath)
                        guard !Task.isCancelled else { return }
                        let imageBox = SendableImageBox(image: NSImage(data: data))
                        guard !Task.isCancelled else { return }
                        await MainActor.run {
                            guard !Task.isCancelled else { return }
                            if !wasCached {
                                storeBox.store?.storeCachedClipImageData(data, for: relativePath, ifMatching: engine)
                            }
                            if let decoded = imageBox.image {
                                completion(.image(decoded))
                            } else {
                                completion(.failure("无法解码该图片。"))
                            }
                        }
                    } catch {
                        guard !Task.isCancelled else { return }
                        let message = FoldclipStore.userFacingErrorMessage(for: error)
                        await MainActor.run {
                            guard !Task.isCancelled else { return }
                            completion(.failure(message))
                        }
                    }
                }
                return { task.cancel() }
            }

            let task = Task.detached(priority: .userInitiated) {
                guard !Task.isCancelled else { return }
                do {
                    let rawText = try engine.loadClipText(relativePath: relativePath)
                    guard !Task.isCancelled else { return }
                    let truncated = PreviewPopoverController.truncatePreviewText(rawText)
                    guard !Task.isCancelled else { return }
                    await MainActor.run {
                        guard !Task.isCancelled else { return }
                        completion(.text(truncated.text, isTruncated: truncated.isTruncated))
                    }
                } catch {
                    guard !Task.isCancelled else { return }
                    let message = FoldclipStore.userFacingErrorMessage(for: error)
                    await MainActor.run {
                        guard !Task.isCancelled else { return }
                        completion(.failure(message))
                    }
                }
            }
            return { task.cancel() }
        }
    }

    public static let immediate = PreviewContentLoader { selection, kind, store, completion in
        switch selection {
        case .clip(let relativePath):
            if kind == .file {
                do {
                    let paths = try store.clipFilePaths(relativePath: relativePath)
                    completion(.files(PreviewPopoverController.inspectFileMetadata(paths: paths)))
                } catch {
                    completion(.failure(FoldclipStore.userFacingErrorMessage(for: error)))
                }
            } else if kind == .image {
                do {
                    let data = try store.clipImage(relativePath: relativePath)
                    if let decoded = NSImage(data: data) {
                        completion(.image(decoded))
                    } else {
                        completion(.failure("无法解码该图片。"))
                    }
                } catch {
                    completion(.failure(FoldclipStore.userFacingErrorMessage(for: error)))
                }
            } else {
                do {
                    let rawText = try store.clipText(relativePath: relativePath)
                    let truncated = PreviewPopoverController.truncatePreviewText(rawText)
                    completion(.text(truncated.text, isTruncated: truncated.isTruncated))
                } catch {
                    completion(.failure(FoldclipStore.userFacingErrorMessage(for: error)))
                }
            }
        case .snippet(let relativePath):
            let body = store.snippetBody(forRelativePath: relativePath)
                ?? store.snippets.first(where: { $0.summary.relativePath == relativePath })?.body
                ?? (try? store.clipText(relativePath: relativePath))
                ?? ""
            let truncated = PreviewPopoverController.truncatePreviewText(body)
            completion(.text(truncated.text, isTruncated: truncated.isTruncated))
        }
        return {}
    }
}

private struct SendableImageBox: @unchecked Sendable {
    let image: NSImage?
}

@MainActor
private final class WeakStoreBox {
    weak var store: FoldclipStore?

    init(_ store: FoldclipStore) {
        self.store = store
    }
}

/// Side preview for one clip / snippet. The only place that loads full text or the original
/// image (`load_clip_text` / `load_clip_image`); everything is released on close.
@MainActor
@Observable
public final class PreviewPopoverController {
    public static let size = NSSize(width: 340, height: 480)
    nonisolated public static let maxPreviewTextBytes = 64 * 1024
    private static let gap: CGFloat = 8

    public private(set) var text: String?
    public private(set) var isTruncated = false
    public private(set) var image: NSImage?
    public private(set) var fileEntries: [FilePreviewEntry]?
    public private(set) var failureText: String?
    public private(set) var isLoading = false
    public private(set) var isShown = false
    private(set) var contentVersion: UInt64 = 0
    var onHoverChange: ((Bool) -> Void)?

    @ObservationIgnored private let contentLoader: PreviewContentLoader
    @ObservationIgnored private var panel: NonKeyPanel?
    @ObservationIgnored private(set) var hostingView: PreviewTrackingHostingView<PreviewPopoverView>?
    @ObservationIgnored private(set) weak var textView: NSTextView?
    @ObservationIgnored private var shownKey: String?
    @ObservationIgnored private var loadGeneration: UInt64 = 0
    @ObservationIgnored private var cancelCurrentLoad: PreviewContentLoader.CancelHandle?

    public init(contentLoader: PreviewContentLoader = .live) {
        self.contentLoader = contentLoader
    }

    var panelFrame: CGRect? {
        panel?.frame
    }

    /// Inspects filesystem metadata (`stat` only, never opening or decoding file contents) for
    /// a `File Clip`'s ordered paths.
    nonisolated public static func inspectFileMetadata(paths: [String]) -> [FilePreviewEntry] {
        let fileManager = FileManager.default
        return paths.map { path in
            let lastComponent = (path as NSString).lastPathComponent
            let name = lastComponent.isEmpty ? path : lastComponent
            var isDirectory = ObjCBool(false)
            let exists = fileManager.fileExists(atPath: path, isDirectory: &isDirectory)
            guard exists else {
                return FilePreviewEntry(
                    path: path,
                    name: name,
                    byteSize: nil,
                    isDirectory: false,
                    exists: false
                )
            }
            let byteSize: UInt64?
            if isDirectory.boolValue {
                byteSize = nil
            } else {
                let attrs = try? fileManager.attributesOfItem(atPath: path)
                byteSize = (attrs?[.size] as? NSNumber)?.uint64Value
            }
            return FilePreviewEntry(
                path: path,
                name: name,
                byteSize: byteSize,
                isDirectory: isDirectory.boolValue,
                exists: true
            )
        }
    }

    nonisolated public static func truncatePreviewText(
        _ text: String,
        maxUTF8Bytes: Int = maxPreviewTextBytes
    ) -> TruncatedPreviewText {
        let utf8 = text.utf8
        guard utf8.count > maxUTF8Bytes else {
            return TruncatedPreviewText(text: text, isTruncated: false)
        }
        guard maxUTF8Bytes > 0 else {
            return TruncatedPreviewText(text: "", isTruncated: true)
        }
        var boundary = utf8.index(utf8.startIndex, offsetBy: maxUTF8Bytes)
        var aligned = String.Index(boundary, within: text)
        while aligned == nil && boundary > utf8.startIndex {
            boundary = utf8.index(before: boundary)
            aligned = String.Index(boundary, within: text)
        }
        guard let aligned else {
            return TruncatedPreviewText(text: "", isTruncated: true)
        }
        return TruncatedPreviewText(text: String(text[..<aligned]), isTruncated: true)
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
        let needsLoad = shownKey != key
        if needsLoad {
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
        if needsLoad {
            startLoad(selection, kind: kind, store: store)
        }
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
        cancelCurrentLoad?()
        cancelCurrentLoad = nil
        loadGeneration &+= 1
        if isShown {
            panel?.orderOut(nil)
        }
        isShown = false
        isLoading = false
        text = nil
        isTruncated = false
        image = nil
        fileEntries = nil
        failureText = nil
        shownKey = nil
        contentVersion &+= 1
        clearTextViewStorage()
    }

    func registerTextView(_ textView: NSTextView) {
        self.textView = textView
    }

    private func startLoad(_ selection: PanelSelection, kind: ClipKind?, store: FoldclipStore) {
        cancelCurrentLoad?()
        cancelCurrentLoad = nil
        loadGeneration &+= 1
        let generation = loadGeneration

        text = nil
        isTruncated = false
        image = nil
        fileEntries = nil
        failureText = nil
        isLoading = true
        contentVersion &+= 1
        clearTextViewStorage()

        var completedSynchronously = false
        let cancelHandle = contentLoader.load(selection, kind: kind, store: store) { [weak self] outcome in
            completedSynchronously = true
            self?.applyLoadOutcome(outcome, generation: generation)
        }
        if !completedSynchronously && isShown && loadGeneration == generation {
            cancelCurrentLoad = cancelHandle
        }
    }

    private func applyLoadOutcome(_ outcome: PreviewLoadOutcome, generation: UInt64) {
        guard isShown, loadGeneration == generation else { return }
        cancelCurrentLoad = nil
        isLoading = false
        switch outcome {
        case .text(let loadedText, let truncated):
            text = loadedText
            isTruncated = truncated
            image = nil
            fileEntries = nil
            failureText = nil
        case .image(let decodedImage):
            text = nil
            isTruncated = false
            image = decodedImage
            fileEntries = nil
            failureText = nil
        case .files(let entries):
            text = nil
            isTruncated = false
            image = nil
            fileEntries = entries
            failureText = nil
        case .failure(let message):
            text = nil
            isTruncated = false
            image = nil
            fileEntries = nil
            failureText = message
        }
        contentVersion &+= 1
    }

    private func clearTextViewStorage() {
        guard let textView, !textView.string.isEmpty else { return }
        textView.string = ""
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
        let hosting = PreviewTrackingHostingView(rootView: PreviewPopoverView(controller: self))
        hosting.sizingOptions = []
        hosting.frame = NSRect(origin: .zero, size: Self.size)
        hosting.onHoverChange = { [weak self] inside in
            self?.onHoverChange?(inside)
        }
        configureRoundedPanelLayer(hosting)
        panel.contentView = hosting
        self.hostingView = hosting
        self.panel = panel
        return panel
    }
}

final class PreviewTrackingHostingView<Content: View>: NSHostingView<Content> {
    var onHoverChange: ((Bool) -> Void)?
    private var hoverTrackingArea: NSTrackingArea?

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        installHoverTrackingArea()
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        installHoverTrackingArea()
    }

    private func installHoverTrackingArea() {
        if let hoverTrackingArea {
            removeTrackingArea(hoverTrackingArea)
        }
        let area = NSTrackingArea(
            rect: .zero,
            options: [.mouseEnteredAndExited, .activeAlways, .inVisibleRect],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(area)
        hoverTrackingArea = area
    }

    override func mouseEntered(with event: NSEvent) {
        super.mouseEntered(with: event)
        onHoverChange?(true)
    }

    override func mouseExited(with event: NSEvent) {
        super.mouseExited(with: event)
        onHoverChange?(false)
    }
}

private struct PreviewTextView: NSViewRepresentable {
    private static let previewFont = NSFont.monospacedSystemFont(
        ofSize: NSFont.preferredFont(forTextStyle: .callout).pointSize,
        weight: .regular
    )

    let text: String
    let contentVersion: UInt64
    let controller: PreviewPopoverController

    final class Coordinator {
        var lastVersion: UInt64?
    }

    func makeCoordinator() -> Coordinator {
        Coordinator()
    }

    func makeNSView(context: Context) -> NSScrollView {
        let scrollView = NSScrollView()
        scrollView.hasVerticalScroller = true
        scrollView.hasHorizontalScroller = false
        scrollView.autohidesScrollers = true
        scrollView.drawsBackground = false
        scrollView.borderType = .noBorder

        // Use TextKit 2 (`usingTextLayoutManager: true`) and never access `textView.layoutManager`,
        // which would trigger TextKit 1 compatibility fallback.
        let textView = NSTextView(usingTextLayoutManager: true)
        textView.isEditable = false
        textView.isSelectable = true
        textView.drawsBackground = false
        textView.isRichText = false
        textView.importsGraphics = false
        textView.allowsUndo = false
        textView.usesFindBar = false
        textView.isHorizontallyResizable = false
        textView.isVerticallyResizable = true
        textView.autoresizingMask = [.width]
        textView.minSize = .zero
        textView.maxSize = NSSize(width: CGFloat.greatestFiniteMagnitude, height: CGFloat.greatestFiniteMagnitude)
        textView.textContainer?.widthTracksTextView = true
        textView.textContainer?.lineFragmentPadding = 0
        textView.textContainerInset = NSSize(width: FoldclipTheme.Spacing.md, height: FoldclipTheme.Spacing.md)

        textView.isContinuousSpellCheckingEnabled = false
        textView.isGrammarCheckingEnabled = false
        textView.isAutomaticSpellingCorrectionEnabled = false
        textView.isAutomaticLinkDetectionEnabled = false
        textView.isAutomaticDataDetectionEnabled = false
        textView.isAutomaticTextReplacementEnabled = false
        textView.isAutomaticQuoteSubstitutionEnabled = false
        textView.isAutomaticDashSubstitutionEnabled = false
        textView.smartInsertDeleteEnabled = false

        textView.font = Self.previewFont
        textView.textColor = .labelColor
        textView.string = text
        context.coordinator.lastVersion = contentVersion

        scrollView.documentView = textView
        controller.registerTextView(textView)
        return scrollView
    }

    func updateNSView(_ scrollView: NSScrollView, context: Context) {
        guard let textView = scrollView.documentView as? NSTextView else { return }
        controller.registerTextView(textView)
        guard context.coordinator.lastVersion != contentVersion else { return }
        context.coordinator.lastVersion = contentVersion
        if textView.string != text {
            textView.string = text
        }
        textView.font = Self.previewFont
        textView.textColor = .labelColor
        textView.setSelectedRange(NSRange(location: 0, length: 0))
        scrollView.contentView.scroll(to: .zero)
        scrollView.reflectScrolledClipView(scrollView.contentView)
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
        Group {
            if let image = controller.image {
                ScrollView {
                    Image(nsImage: image)
                        .resizable()
                        .scaledToFit()
                        .adaptiveImageOutline(cornerRadius: Self.imageCornerRadius)
                        .padding(FoldclipTheme.Spacing.sm)
                }
            } else if let fileEntries = controller.fileEntries {
                FilePreviewListView(entries: fileEntries)
            } else if let text = controller.text {
                VStack(spacing: 0) {
                    PreviewTextView(
                        text: text,
                        contentVersion: controller.contentVersion,
                        controller: controller
                    )
                    if controller.isTruncated {
                        truncationNoticeBar
                    }
                }
            } else if controller.isLoading {
                ProgressView()
                    .controlSize(.small)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ScrollView {
                    Text(controller.failureText ?? "暂无可预览内容")
                        .foregroundStyle(FoldclipTheme.Contrast.secondaryTextColor(isSelected: false, for: colorScheme))
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(FoldclipTheme.Spacing.md)
                }
            }
        }
        .frame(width: PreviewPopoverController.size.width, height: PreviewPopoverController.size.height)
        .floatingPanelSurface()
    }

    private var truncationNoticeBar: some View {
        HStack(spacing: FoldclipTheme.Spacing.xs) {
            Text("内容过长，仅预览前 64 KB，粘贴或复制仍为完整内容")
                .font(.caption)
                .foregroundStyle(FoldclipTheme.Contrast.secondaryTextColor(isSelected: false, for: colorScheme))
                .lineLimit(2)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, FoldclipTheme.Spacing.md)
        .padding(.vertical, FoldclipTheme.Spacing.sm)
        .background(FoldclipTheme.Surface.footerFillColor(for: colorScheme))
        .overlay(alignment: .top) {
            Rectangle()
                .fill(FoldclipTheme.Border.adaptiveStrokeColor(for: colorScheme))
                .frame(height: 1)
        }
    }
}

private struct FilePreviewListView: View {
    let entries: [FilePreviewEntry]
    @Environment(\.colorScheme) private var colorScheme

    private var missingCount: Int {
        entries.filter { !$0.exists }.count
    }

    var body: some View {
        VStack(spacing: 0) {
            summaryHeader
            Divider()
            ScrollView {
                LazyVStack(alignment: .leading, spacing: FoldclipTheme.Spacing.sm) {
                    ForEach(Array(entries.enumerated()), id: \.offset) { _, entry in
                        entryRow(entry)
                    }
                }
                .padding(FoldclipTheme.Spacing.md)
            }
        }
    }

    private var summaryHeader: some View {
        HStack(spacing: FoldclipTheme.Spacing.xs) {
            Image(systemName: "doc.on.doc")
                .font(.system(size: 12))
                .foregroundStyle(FoldclipTheme.Contrast.iconColor(isSelected: false, for: colorScheme))
            Text("文件引用 · \(entries.count) 项")
                .font(.system(size: 12, weight: .semibold))
                .monospacedDigit()
            Spacer(minLength: 0)
            if missingCount > 0 {
                Text("\(missingCount) 项缺失")
                    .font(.caption.weight(.medium))
                    .foregroundStyle(.red)
            }
        }
        .padding(.horizontal, FoldclipTheme.Spacing.md)
        .padding(.vertical, FoldclipTheme.Spacing.sm)
        .background(FoldclipTheme.Surface.footerFillColor(for: colorScheme))
    }

    private func entryRow(_ entry: FilePreviewEntry) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            HStack(spacing: FoldclipTheme.Spacing.xs) {
                Image(systemName: entry.exists ? (entry.isDirectory ? "folder.fill" : "doc.fill") : "exclamationmark.triangle.fill")
                    .font(.system(size: 11))
                    .foregroundStyle(entry.exists ? FoldclipTheme.Contrast.iconColor(isSelected: false, for: colorScheme) : .red)
                Text(entry.name)
                    .font(.system(size: 12.5, weight: .medium))
                    .foregroundStyle(entry.exists ? Color.primary : Color.red)
                    .lineLimit(1)
                    .truncationMode(.middle)
                Spacer(minLength: FoldclipTheme.Spacing.xs)
                Text(metaBadge(for: entry))
                    .font(.caption2.monospacedDigit())
                    .foregroundStyle(entry.exists ? Color.secondary : Color.red)
            }
            Text(entry.path)
                .font(.system(size: 11, design: .monospaced))
                .foregroundStyle(entry.exists ? .secondary : .tertiary)
                .lineLimit(2)
                .truncationMode(.middle)
                .textSelection(.enabled)
        }
        .padding(FoldclipTheme.Spacing.sm)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            RoundedRectangle(cornerRadius: FoldclipTheme.Radius.control, style: .continuous)
                .fill(entry.exists ? FoldclipTheme.Surface.controlFillColor(for: colorScheme) : Color.red.opacity(0.08))
        )
        .opacity(entry.exists ? 1 : 0.85)
    }

    private func metaBadge(for entry: FilePreviewEntry) -> String {
        if !entry.exists {
            return "已移动或不存在"
        }
        if entry.isDirectory {
            return "文件夹"
        }
        if let byteSize = entry.byteSize {
            return ByteCountFormatter.string(fromByteCount: Int64(clamping: byteSize), countStyle: .file)
        }
        return "文件"
    }
}
