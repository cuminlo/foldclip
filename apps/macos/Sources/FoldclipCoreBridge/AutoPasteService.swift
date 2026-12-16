import AppKit
import ApplicationServices
import Carbon.HIToolbox
import CoreGraphics
import Foundation

/// A clip the user selected for pasting.
public struct AutoPasteRequest: Equatable, Sendable {
    public var text: String
    /// Relative path of the clip inside the Sync Folder (or local File Clip key); `nil` for Snippets.
    public var sourceRelativePath: String?
    /// `true` for clips that live under `history/` (including local File Clips), `false` for pinned clips and Snippets.
    public var isHistoryClip: Bool
    /// Encoded image for Image Clips; written instead of `text` when present.
    public var imagePNGData: Data?
    /// Ordered local file paths for File Clips.
    public var filePaths: [String]?

    public init(
        text: String,
        sourceRelativePath: String?,
        isHistoryClip: Bool,
        imagePNGData: Data? = nil,
        filePaths: [String]? = nil
    ) {
        self.text = text
        self.sourceRelativePath = sourceRelativePath
        self.isHistoryClip = isHistoryClip
        self.imagePNGData = imagePNGData
        self.filePaths = filePaths
    }
}

public enum AutoPasteDelivery: Equatable, Sendable {
    /// The clipboard holds the clip; the user pastes manually.
    case clipboardOnly
    /// The clipboard holds the clip and ⌘V was scheduled for the previous frontmost app.
    case clipboardAndPaste
    /// Paste was blocked before touching the clipboard (e.g. referenced file(s) missing).
    case blocked
}

/// Lightweight hint for the UI ("paste sent", "enable Accessibility to auto-paste", …).
public enum AutoPasteNotice: Equatable, Sendable {
    case accessibilityNotGranted
    case autoPasteDisabled
    case noFrontmostApplication
    case pasteDispatchFailed
    case missingFiles(count: Int)
}

public struct AutoPasteOutcome: Equatable, Sendable {
    public var delivery: AutoPasteDelivery
    public var notice: AutoPasteNotice?
    /// Relative path that was promoted to the top of history, when applicable.
    public var promotedRelativePath: String?
    /// The pasteboard change count registered as a self write (prevents re-capture).
    public var changeCount: Int

    public init(delivery: AutoPasteDelivery, notice: AutoPasteNotice?, promotedRelativePath: String?, changeCount: Int) {
        self.delivery = delivery
        self.notice = notice
        self.promotedRelativePath = promotedRelativePath
        self.changeCount = changeCount
    }
}

/// Brings back the application the user was in before the panel took focus.
public protocol FrontmostApplicationRestoring: AnyObject {
    /// Remembers the application that should receive the paste (skipping our own).
    func rememberFrontmostApplication(_ application: SourceApplication?)
    /// Activates the remembered application. Returns `false` when there is none or it failed.
    func restoreFrontmostApplication() -> Bool
}

/// Sends the system paste shortcut to the frontmost application.
public protocol PasteKeystrokeDispatching: AnyObject {
    @discardableResult
    func dispatchPasteShortcut() -> Bool
}

@MainActor
public protocol AutoPasteControlling: AnyObject {
    /// Fills the clipboard and, when enabled and permitted, sends ⌘V to the previous app.
    @discardableResult
    func autoPaste(_ request: AutoPasteRequest) -> AutoPasteOutcome
    /// Fills the clipboard only (plain text); never sends ⌘V. Used for Option+Enter.
    @discardableResult
    func fillClipboardOnly(_ request: AutoPasteRequest) -> AutoPasteOutcome
}

/// Runs `body` on the main actor after `delay`. Injectable so tests can run it inline.
public typealias MainActorScheduler = @MainActor (Duration, @escaping @MainActor () -> Void) -> Void

public enum MainActorSchedulers {
    public static let deferred: MainActorScheduler = { delay, body in
        Task { @MainActor in
            if delay > .zero {
                try? await Task.sleep(for: delay)
            }
            body()
        }
    }

    public static let immediate: MainActorScheduler = { _, body in
        body()
    }
}

public final class WorkspaceFocusRestorer: FrontmostApplicationRestoring {
    private weak var previousApplication: NSRunningApplication?

    public init() {}

    public func rememberFrontmostApplication(_ application: SourceApplication?) {
        guard let bundleIdentifier = application?.bundleIdentifier,
              bundleIdentifier != Bundle.main.bundleIdentifier,
              let candidate = NSRunningApplication.runningApplications(withBundleIdentifier: bundleIdentifier).first
        else {
            return
        }
        previousApplication = candidate
    }

    @discardableResult
    public func restoreFrontmostApplication() -> Bool {
        guard let previousApplication, previousApplication.isTerminated == false else {
            return false
        }
        return previousApplication.activate()
    }
}

public final class PasteKeystrokeDispatcher: PasteKeystrokeDispatching {
    public init() {}

    @discardableResult
    public func dispatchPasteShortcut() -> Bool {
        guard let source = CGEventSource(stateID: .combinedSessionState),
              let keyDown = CGEvent(keyboardEventSource: source, virtualKey: CGKeyCode(kVK_ANSI_V), keyDown: true),
              let keyUp = CGEvent(keyboardEventSource: source, virtualKey: CGKeyCode(kVK_ANSI_V), keyDown: false)
        else {
            return false
        }
        for event in [keyDown, keyUp] {
            event.flags = .maskCommand
            event.post(tap: .cghidEventTap)
        }
        return true
    }
}

/// Writes a clip to the pasteboard marked as internal (so the monitor does not re-capture it),
/// optionally promotes it, and sends ⌘V to the previous application when Accessibility is
/// granted and auto-paste is enabled. Otherwise it only fills the clipboard and reports why.
@MainActor
public final class AutoPasteService: AutoPasteControlling {
    public nonisolated static let defaultDispatchDelay: Duration = .milliseconds(40)

    public let preferences: LocalPreferencesStore
    public let clipboard: PasteboardWriting
    public let selfWrites: SelfWriteRegistry
    public let focusRestorer: FrontmostApplicationRestoring
    public let dispatcher: PasteKeystrokeDispatching
    public let isAccessibilityTrusted: @MainActor () -> Bool
    public let fileExists: @MainActor (String) -> Bool
    public let scheduler: MainActorScheduler
    public let dispatchDelay: Duration
    /// Called on the main actor when the delayed ⌘V could not be posted.
    public var onDispatchFailure: (@MainActor () -> Void)?
    /// Promotes history clips after paste; the store is optional so the service can be used
    /// before the engine is open.
    public weak var store: FoldclipStore?

    public private(set) var lastOutcome: AutoPasteOutcome?

    public init(
        preferences: LocalPreferencesStore,
        clipboard: PasteboardWriting,
        selfWrites: SelfWriteRegistry,
        focusRestorer: FrontmostApplicationRestoring,
        dispatcher: PasteKeystrokeDispatching,
        store: FoldclipStore?,
        isAccessibilityTrusted: @escaping @MainActor () -> Bool = { AXIsProcessTrusted() },
        fileExists: @escaping @MainActor (String) -> Bool = AutoPasteService.defaultFileExists,
        scheduler: @escaping MainActorScheduler = MainActorSchedulers.deferred,
        dispatchDelay: Duration = AutoPasteService.defaultDispatchDelay
    ) {
        self.preferences = preferences
        self.clipboard = clipboard
        self.selfWrites = selfWrites
        self.focusRestorer = focusRestorer
        self.dispatcher = dispatcher
        self.store = store
        self.isAccessibilityTrusted = isAccessibilityTrusted
        self.fileExists = fileExists
        self.scheduler = scheduler
        self.dispatchDelay = dispatchDelay
    }

    public nonisolated static func defaultFileExists(_ path: String) -> Bool {
        FileManager.default.fileExists(atPath: path)
    }

    @discardableResult
    public func autoPaste(_ request: AutoPasteRequest) -> AutoPasteOutcome {
        if let filePaths = request.filePaths, !filePaths.isEmpty {
            let missingCount = filePaths.reduce(into: 0) { count, path in
                if !fileExists(path) {
                    count += 1
                }
            }
            if missingCount > 0 {
                return finish(
                    delivery: .blocked,
                    notice: .missingFiles(count: missingCount),
                    promoted: nil,
                    changeCount: 0
                )
            }
        }
        let changeCount = writeAndRegister(request, asPlainTextPaths: false)
        let promoted = promoteIfNeeded(request)
        guard preferences.preferences.autoPasteEnabled else {
            return finish(delivery: .clipboardOnly, notice: .autoPasteDisabled, promoted: promoted, changeCount: changeCount)
        }
        guard isAccessibilityTrusted() else {
            return finish(delivery: .clipboardOnly, notice: .accessibilityNotGranted, promoted: promoted, changeCount: changeCount)
        }
        guard focusRestorer.restoreFrontmostApplication() else {
            return finish(delivery: .clipboardOnly, notice: .noFrontmostApplication, promoted: promoted, changeCount: changeCount)
        }
        scheduler(dispatchDelay) { [dispatcher, weak self] in
            if !dispatcher.dispatchPasteShortcut() {
                self?.onDispatchFailure?()
            }
        }
        return finish(delivery: .clipboardAndPaste, notice: nil, promoted: promoted, changeCount: changeCount)
    }

    @discardableResult
    public func fillClipboardOnly(_ request: AutoPasteRequest) -> AutoPasteOutcome {
        let changeCount = writeAndRegister(request, asPlainTextPaths: true)
        let promoted = promoteIfNeeded(request)
        return finish(delivery: .clipboardOnly, notice: nil, promoted: promoted, changeCount: changeCount)
    }

    private func writeAndRegister(_ request: AutoPasteRequest, asPlainTextPaths: Bool) -> Int {
        let changeCount: Int
        if let filePaths = request.filePaths, !filePaths.isEmpty {
            let fallbackText = filePaths.joined(separator: "\n")
            if asPlainTextPaths {
                changeCount = clipboard.write(text: fallbackText, markingInternal: true)
            } else {
                let urls = filePaths.map { URL(fileURLWithPath: $0) }
                changeCount = clipboard.write(
                    fileURLs: urls,
                    fallbackPlainText: fallbackText,
                    markingInternal: true
                )
            }
        } else if let pngData = request.imagePNGData {
            changeCount = clipboard.write(pngData: pngData, markingInternal: true)
        } else {
            changeCount = clipboard.write(text: request.text, markingInternal: true)
        }
        selfWrites.register(changeCount: changeCount)
        return changeCount
    }

    private func promoteIfNeeded(_ request: AutoPasteRequest) -> String? {
        guard request.isHistoryClip,
              let relativePath = request.sourceRelativePath,
              preferences.preferences.promoteOnPaste,
              let store
        else {
            return nil
        }
        do {
            if case let .promoted(moved) = try store.promoteHistoryClip(relativePath: relativePath) {
                return moved.toRelativePath
            }
            return nil
        } catch {
            return nil
        }
    }

    private func finish(
        delivery: AutoPasteDelivery,
        notice: AutoPasteNotice?,
        promoted: String?,
        changeCount: Int
    ) -> AutoPasteOutcome {
        let outcome = AutoPasteOutcome(
            delivery: delivery,
            notice: notice,
            promotedRelativePath: promoted,
            changeCount: changeCount
        )
        lastOutcome = outcome
        return outcome
    }
}
