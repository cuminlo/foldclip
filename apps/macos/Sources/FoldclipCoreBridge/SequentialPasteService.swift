import AppKit
import Foundation

/// Read access Sequential Paste needs from the store.
@MainActor
public protocol SequentialPasteStoring: AnyObject {
    /// Every History Clip newest first, in the order the panel lists them.
    func allHistoryClips() throws -> [ClipSummary]
    func clipText(relativePath: String) throws -> String
    func clipFilePaths(relativePath: String) throws -> [String]
    /// Loads an image clip from the Sync Folder, bypassing any preview cache so a deleted or
    /// moved file fails instead of returning stale bytes.
    func uncachedClipImage(relativePath: String) throws -> Data
}

extension FoldclipStore: SequentialPasteStoring {}

/// The panel surface Sequential Paste hides before dispatching a paste.
@MainActor
public protocol PanelVisibilityControlling: AnyObject {
    var isShown: Bool { get }
    func hide(restoreFocus: Bool)
}

extension FloatingPanelController: PanelVisibilityControlling {}

/// Drives Sequential Paste (ADR 0008): each trigger pastes the next clip of a history list
/// frozen when the session started. All state lives in memory; a new session starts when none
/// is active, after 60 s without an operation, or when another application changed the clipboard.
@MainActor
public final class SequentialPasteService {
    /// Triggers closer than this are repeats (key auto-repeat, double presses) and do nothing.
    public static let debounceInterval: TimeInterval = 0.25
    /// Idle time after which the next trigger starts over from the newest clip.
    public static let sessionTimeout: TimeInterval = 60
    public static let endOfListMessage = ToastMessage("没有可继续粘贴的条目")
    public static let nothingToPasteMessage = ToastMessage("没有可粘贴的条目")

    public let store: SequentialPasteStoring
    public let autoPaste: AutoPasteControlling
    public let panel: PanelVisibilityControlling
    public let frontmostApplication: FrontmostApplicationProviding
    public let pasteboard: PasteboardSnapshotProviding
    public let selfWrites: SelfWriteRegistry
    public let fileExists: @MainActor (String) -> Bool
    public let now: @MainActor () -> Date
    /// Surfaces an Auto-Paste notice as a toast; the payload may carry an action for its button.
    public let notify: @MainActor (ToastMessage) -> Void

    /// History at session start, newest first; `cursor` indexes into it.
    private(set) var snapshot: [ClipSummary] = []
    private(set) var cursor = 0
    private(set) var isActive = false
    private(set) var isDispatching = false
    private(set) var lastOperationDate: Date?
    private var lastTriggerDate: Date?
    private var lastProcessedChangeCount: Int?
    private var externalClipboardWritePending = false

    public init(
        store: SequentialPasteStoring,
        autoPaste: AutoPasteControlling,
        panel: PanelVisibilityControlling,
        frontmostApplication: FrontmostApplicationProviding,
        pasteboard: PasteboardSnapshotProviding,
        selfWrites: SelfWriteRegistry,
        fileExists: @escaping @MainActor (String) -> Bool = AutoPasteService.defaultFileExists,
        now: @escaping @MainActor () -> Date = { Date() },
        notify: @escaping @MainActor (ToastMessage) -> Void
    ) {
        self.store = store
        self.autoPaste = autoPaste
        self.panel = panel
        self.frontmostApplication = frontmostApplication
        self.pasteboard = pasteboard
        self.selfWrites = selfWrites
        self.fileExists = fileExists
        self.now = now
        self.notify = notify
    }

    /// The only entry point; the hotkey handler calls it directly.
    public func trigger() {
        let timestamp = now()
        if let lastTriggerDate, timestamp.timeIntervalSince(lastTriggerDate) < Self.debounceInterval {
            return
        }
        lastTriggerDate = timestamp
        guard !isDispatching else { return }

        let changeCount = pasteboard.currentSnapshot()?.changeCount
        if startsNewSession(changeCount: changeCount, at: timestamp), !startSession() {
            return
        }
        guard !snapshot.isEmpty else {
            notify(Self.nothingToPasteMessage)
            return
        }
        guard cursor < snapshot.count else {
            notify(Self.endOfListMessage)
            return
        }
        while cursor < snapshot.count {
            if let request = pasteRequest(for: snapshot[cursor]) {
                deliver(request)
                return
            }
            cursor += 1
        }
        notify(Self.nothingToPasteMessage)
    }

    /// Marks the pasteboard as changed outside Sequential Paste's own delivery (for example by
    /// Sync Auto-Copy), so the next trigger starts a new session from the newest History Clip.
    public func noteExternalClipboardWrite() {
        externalClipboardWritePending = true
    }

    private func startsNewSession(changeCount: Int?, at timestamp: Date) -> Bool {
        guard isActive, let lastOperationDate else { return true }
        if externalClipboardWritePending { return true }
        if timestamp.timeIntervalSince(lastOperationDate) >= Self.sessionTimeout { return true }
        if let changeCount, let lastProcessedChangeCount, changeCount != lastProcessedChangeCount {
            return !selfWrites.isRegistered(changeCount)
        }
        return false
    }

    private func startSession() -> Bool {
        externalClipboardWritePending = false
        cursor = 0
        lastOperationDate = nil
        lastProcessedChangeCount = nil
        do {
            snapshot = try store.allHistoryClips()
        } catch {
            isActive = false
            snapshot = []
            notify(ToastMessage(FoldclipStore.userFacingErrorMessage(for: error)))
            return false
        }
        isActive = true
        return true
    }

    /// Loads the candidate lazily; `nil` when it can no longer be pasted (deleted, pinned,
    /// converted to a Snippet, unreadable image, or a File Clip whose files are gone).
    private func pasteRequest(for clip: ClipSummary) -> AutoPasteRequest? {
        let relativePath = clip.relativePath
        do {
            switch clip.kind {
            case .image:
                return AutoPasteRequest(
                    text: "",
                    sourceRelativePath: relativePath,
                    isHistoryClip: clip.zone == .history,
                    imagePNGData: try store.uncachedClipImage(relativePath: relativePath)
                )
            case .file:
                let paths = try store.clipFilePaths(relativePath: relativePath)
                guard !paths.isEmpty, paths.allSatisfy({ fileExists($0) }) else { return nil }
                return AutoPasteRequest(
                    text: paths.joined(separator: "\n"),
                    sourceRelativePath: relativePath,
                    isHistoryClip: clip.zone == .history,
                    filePaths: paths
                )
            case .text:
                return AutoPasteRequest(
                    text: try store.clipText(relativePath: relativePath),
                    sourceRelativePath: relativePath,
                    isHistoryClip: clip.zone == .history
                )
            }
        } catch {
            return nil
        }
    }

    private func deliver(_ request: AutoPasteRequest) {
        let destination: SequentialPasteDestination
        if panel.isShown {
            // The paste path reactivates the application remembered when the panel opened.
            panel.hide(restoreFocus: false)
            destination = .rememberedApplication
        } else if let frontmost = frontmostApplication.frontmostApplication,
                  frontmost.bundleIdentifier != Bundle.main.bundleIdentifier {
            // Panel hidden: paste into whichever application is frontmost now.
            destination = .frontmostApplication
        } else {
            destination = .clipboardOnly
        }
        isDispatching = true
        autoPaste.sequentialPaste(request, destination: destination) { [weak self] outcome in
            guard let self else { return }
            self.isDispatching = false
            self.lastOperationDate = self.now()
            self.lastProcessedChangeCount = outcome.changeCount
            if outcome.delivery == .clipboardAndPaste {
                self.cursor += 1
            }
            if let notice = outcome.notice {
                self.notify(notice.toast)
            }
        }
    }
}
