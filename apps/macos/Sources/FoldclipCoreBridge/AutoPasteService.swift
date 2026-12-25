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

public extension AutoPasteNotice {
    /// Toast text for the notice; shared by the panel and Sequential Paste.
    var message: String {
        switch self {
        case .accessibilityNotGranted:
            return "已复制 — 请在「系统设置 › 隐私与安全性 › 辅助功能」中允许 Foldclip 以启用自动粘贴"
        case .autoPasteDisabled, .noFrontmostApplication:
            return "已复制到剪贴板"
        case .pasteDispatchFailed:
            return "已复制 — 请按 ⌘V 粘贴"
        case .missingFiles(let count):
            return "有 \(count) 个文件已移动或不存在，已取消粘贴（按 ⌥↵ 可复制路径）"
        }
    }

    /// What the toast shows for this notice; only the Accessibility fallback offers an action.
    var toast: ToastMessage {
        ToastMessage(message, action: self == .accessibilityNotGranted ? .openAccessibilitySettings : nil)
    }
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
    /// Remembers the exact running application instance that should receive the paste, or clears
    /// any stale target when `application` is `nil` or belongs to Foldclip itself.
    func rememberFrontmostRunningApplication(_ application: NSRunningApplication?)
    /// Activates the remembered application. Returns `false` when there is none or it failed.
    func restoreFrontmostApplication() -> Bool
}

public extension FrontmostApplicationRestoring {
    func rememberFrontmostRunningApplication(_ application: NSRunningApplication?) {
        rememberFrontmostApplication(
            application.map {
                SourceApplication(
                    bundleIdentifier: $0.bundleIdentifier,
                    localizedName: $0.localizedName
                )
            }
        )
    }
}

/// Sends the system paste shortcut to the frontmost application.
public protocol PasteKeystrokeDispatching: AnyObject {
    @discardableResult
    func dispatchPasteShortcut() -> Bool
}

/// Where a Sequential Paste delivery sends ⌘V, if anywhere.
public enum SequentialPasteDestination: Equatable, Sendable {
    /// No dispatch: fill the clipboard only.
    case clipboardOnly
    /// Reactivate the application remembered when the panel opened, then paste.
    case rememberedApplication
    /// Send ⌘V to the application that is frontmost now, without restoring a remembered one.
    case frontmostApplication
}

@MainActor
public protocol AutoPasteControlling: AnyObject {
    /// Fills the clipboard and, when enabled and permitted, sends ⌘V to the previous app.
    @discardableResult
    func autoPaste(_ request: AutoPasteRequest) -> AutoPasteOutcome
    /// Fills the clipboard only (plain text); never sends ⌘V. Used for Option+Enter.
    @discardableResult
    func fillClipboardOnly(_ request: AutoPasteRequest) -> AutoPasteOutcome
    /// Sequential Paste path: fills the clipboard without promoting the clip and, when
    /// `destination` allows it, sends ⌘V to that target. `completion` runs exactly once with the
    /// final outcome (`.clipboardAndPaste` only when ⌘V was actually posted).
    func sequentialPaste(
        _ request: AutoPasteRequest,
        destination: SequentialPasteDestination,
        completion: @escaping @MainActor (AutoPasteOutcome) -> Void
    )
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
    private let currentProcessIdentifier: pid_t
    private let currentBundleIdentifier: String?
    private let lookupApplication: (String) -> NSRunningApplication?
    private let activateApplication: (NSRunningApplication) -> Bool

    public init(
        currentProcessIdentifier: pid_t = ProcessInfo.processInfo.processIdentifier,
        currentBundleIdentifier: String? = Bundle.main.bundleIdentifier,
        lookupApplication: @escaping (String) -> NSRunningApplication? = {
            NSRunningApplication.runningApplications(withBundleIdentifier: $0).first
        },
        activateApplication: @escaping (NSRunningApplication) -> Bool = {
            $0.isTerminated == false && $0.activate()
        }
    ) {
        self.currentProcessIdentifier = currentProcessIdentifier
        self.currentBundleIdentifier = currentBundleIdentifier
        self.lookupApplication = lookupApplication
        self.activateApplication = activateApplication
    }

    public var rememberedApplication: NSRunningApplication? {
        previousApplication
    }

    public func rememberFrontmostApplication(_ application: SourceApplication?) {
        guard let bundleIdentifier = application?.bundleIdentifier,
              bundleIdentifier != currentBundleIdentifier
        else {
            previousApplication = nil
            return
        }
        previousApplication = lookupApplication(bundleIdentifier)
    }

    public func rememberFrontmostRunningApplication(_ application: NSRunningApplication?) {
        guard let application else {
            previousApplication = nil
            return
        }
        if application.processIdentifier == currentProcessIdentifier {
            previousApplication = nil
            return
        }
        if let currentBundleIdentifier,
           application.bundleIdentifier == currentBundleIdentifier
        {
            previousApplication = nil
            return
        }
        previousApplication = application
    }

    @discardableResult
    public func restoreFrontmostApplication() -> Bool {
        guard let previousApplication else {
            return false
        }
        return activateApplication(previousApplication)
    }
}

public final class PasteKeystrokeDispatcher: PasteKeystrokeDispatching {
    public nonisolated static let eventSourceStateID: CGEventSourceStateID = .privateState

    public init() {}

    @discardableResult
    public func dispatchPasteShortcut() -> Bool {
        guard let source = CGEventSource(stateID: Self.eventSourceStateID),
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
/// granted and auto-paste is enabled. Otherwise it only fills the clipboard and reports why;
/// the first untrusted attempt per launch also asks macOS for Accessibility trust.
@MainActor
public final class AutoPasteService: AutoPasteControlling {
    public nonisolated static let defaultDispatchDelay: Duration = .milliseconds(40)
    public nonisolated static let defaultModifierPollInterval: Duration = .milliseconds(15)
    public nonisolated static let defaultModifierReleaseTimeout: Duration = .milliseconds(1500)
    /// Physical modifiers that can contaminate synthetic ⌘V; excludes Caps Lock (`.maskAlphaShift`).
    public nonisolated static let trackedModifierFlags: CGEventFlags = [
        .maskCommand,
        .maskAlternate,
        .maskControl,
        .maskShift,
    ]

    public let preferences: LocalPreferencesStore
    public let clipboard: PasteboardWriting
    public let selfWrites: SelfWriteRegistry
    public let focusRestorer: FrontmostApplicationRestoring
    public let dispatcher: PasteKeystrokeDispatching
    public let isAccessibilityTrusted: @MainActor () -> Bool
    public let promptForAccessibilityTrust: @MainActor () -> Void
    public let fileExists: @MainActor (String) -> Bool
    public let areModifierKeysPressed: @MainActor () -> Bool
    public let scheduler: MainActorScheduler
    public let dispatchDelay: Duration
    public let modifierPollInterval: Duration
    public let modifierReleaseTimeout: Duration
    /// Called on the main actor when the delayed ⌘V could not be posted.
    public var onDispatchFailure: (@MainActor () -> Void)?
    /// Promotes history clips after paste; the store is optional so the service can be used
    /// before the engine is open.
    public weak var store: FoldclipStore?

    public private(set) var lastOutcome: AutoPasteOutcome?
    /// Set once the system prompt was shown; cleared whenever the process is seen trusted, so
    /// a later revocation is a new untrusted period that may prompt once more.
    private var hasPromptedForAccessibilityTrust = false

    public init(
        preferences: LocalPreferencesStore,
        clipboard: PasteboardWriting,
        selfWrites: SelfWriteRegistry,
        focusRestorer: FrontmostApplicationRestoring,
        dispatcher: PasteKeystrokeDispatching,
        store: FoldclipStore?,
        isAccessibilityTrusted: @escaping @MainActor () -> Bool = { AXIsProcessTrusted() },
        promptForAccessibilityTrust: @escaping @MainActor () -> Void = AutoPasteService.showSystemAccessibilityPrompt,
        fileExists: @escaping @MainActor (String) -> Bool = AutoPasteService.defaultFileExists,
        areModifierKeysPressed: @escaping @MainActor () -> Bool = AutoPasteService.defaultAreModifierKeysPressed,
        scheduler: @escaping MainActorScheduler = MainActorSchedulers.deferred,
        dispatchDelay: Duration = AutoPasteService.defaultDispatchDelay,
        modifierPollInterval: Duration = AutoPasteService.defaultModifierPollInterval,
        modifierReleaseTimeout: Duration = AutoPasteService.defaultModifierReleaseTimeout
    ) {
        self.preferences = preferences
        self.clipboard = clipboard
        self.selfWrites = selfWrites
        self.focusRestorer = focusRestorer
        self.dispatcher = dispatcher
        self.store = store
        self.isAccessibilityTrusted = isAccessibilityTrusted
        self.promptForAccessibilityTrust = promptForAccessibilityTrust
        self.fileExists = fileExists
        self.areModifierKeysPressed = areModifierKeysPressed
        self.scheduler = scheduler
        self.dispatchDelay = dispatchDelay
        self.modifierPollInterval = modifierPollInterval
        self.modifierReleaseTimeout = modifierReleaseTimeout
    }

    public nonisolated static func defaultFileExists(_ path: String) -> Bool {
        FileManager.default.fileExists(atPath: path)
    }

    public nonisolated static func defaultAreModifierKeysPressed() -> Bool {
        !CGEventSource.flagsState(.hidSystemState).intersection(trackedModifierFlags).isEmpty
    }

    /// Shows the macOS「Foldclip 想要控制这台电脑」prompt (TCC adds the app to the Accessibility
    /// list on demand). Harmless when the process is already trusted.
    public nonisolated static func showSystemAccessibilityPrompt() {
        let options = [kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String: true] as CFDictionary
        _ = AXIsProcessTrustedWithOptions(options)
    }

    @discardableResult
    public func autoPaste(_ request: AutoPasteRequest) -> AutoPasteOutcome {
        if let outcome = blockedOutcome(forMissingFilesIn: request) {
            return outcome
        }
        let changeCount = writeAndRegister(request, asPlainTextPaths: false)
        let promoted = promoteIfNeeded(request)
        return deliver(
            changeCount: changeCount,
            promoted: promoted,
            destination: .rememberedApplication,
            waitForModifierRelease: false
        ) { [weak self] outcome in
            guard outcome.notice == .pasteDispatchFailed else { return }
            self?.onDispatchFailure?()
        }
    }

    /// Sequential Paste: the same clipboard write, file checks and ⌘V delivery as `autoPaste`,
    /// but the clip is never promoted and the dispatch result is reported to this call only.
    public func sequentialPaste(
        _ request: AutoPasteRequest,
        destination: SequentialPasteDestination,
        completion: @escaping @MainActor (AutoPasteOutcome) -> Void
    ) {
        if let outcome = blockedOutcome(forMissingFilesIn: request) {
            completion(outcome)
            return
        }
        let changeCount = writeAndRegister(request, asPlainTextPaths: false)
        _ = deliver(
            changeCount: changeCount,
            promoted: nil,
            destination: destination,
            waitForModifierRelease: true,
            completion: completion
        )
    }

    /// Paste is blocked before touching the clipboard when referenced file(s) are missing.
    private func blockedOutcome(forMissingFilesIn request: AutoPasteRequest) -> AutoPasteOutcome? {
        guard let filePaths = request.filePaths, !filePaths.isEmpty else { return nil }
        let missingCount = filePaths.reduce(into: 0) { count, path in
            if !fileExists(path) {
                count += 1
            }
        }
        guard missingCount > 0 else { return nil }
        return finish(
            delivery: .blocked,
            notice: .missingFiles(count: missingCount),
            promoted: nil,
            changeCount: 0
        )
    }

    /// Shared tail of both paste paths: checks the destination, auto-paste, Accessibility and,
    /// for a remembered target, restoration in that order, then schedules ⌘V. The first
    /// untrusted attempt per launch also shows the system Accessibility prompt.
    /// `.clipboardOnly` only fills the clipboard. `completion` runs exactly once — synchronously
    /// when nothing was scheduled, after the dispatch attempt otherwise. The returned outcome is
    /// the one known at call time (`.clipboardAndPaste` while a dispatch is pending).
    @discardableResult
    private func deliver(
        changeCount: Int,
        promoted: String?,
        destination: SequentialPasteDestination,
        waitForModifierRelease: Bool,
        completion: @escaping @MainActor (AutoPasteOutcome) -> Void
    ) -> AutoPasteOutcome {
        let clipboardOnly: (AutoPasteNotice) -> AutoPasteOutcome = { notice in
            let outcome = self.finish(delivery: .clipboardOnly, notice: notice, promoted: promoted, changeCount: changeCount)
            completion(outcome)
            return outcome
        }
        guard destination != .clipboardOnly else {
            return clipboardOnly(.noFrontmostApplication)
        }
        guard preferences.preferences.autoPasteEnabled else {
            return clipboardOnly(.autoPasteDisabled)
        }
        guard isAccessibilityTrusted() else {
            promptForAccessibilityTrustIfNeeded()
            return clipboardOnly(.accessibilityNotGranted)
        }
        hasPromptedForAccessibilityTrust = false
        if destination == .rememberedApplication {
            guard focusRestorer.restoreFrontmostApplication() else {
                return clipboardOnly(.noFrontmostApplication)
            }
        }
        scheduler(dispatchDelay) { [dispatcher, weak self] in
            guard waitForModifierRelease else {
                let dispatched = dispatcher.dispatchPasteShortcut()
                let outcome = AutoPasteOutcome(
                    delivery: dispatched ? .clipboardAndPaste : .clipboardOnly,
                    notice: dispatched ? nil : .pasteDispatchFailed,
                    promotedRelativePath: promoted,
                    changeCount: changeCount
                )
                self?.lastOutcome = outcome
                completion(outcome)
                return
            }
            guard let self else {
                completion(AutoPasteOutcome(
                    delivery: .clipboardOnly,
                    notice: .pasteDispatchFailed,
                    promotedRelativePath: promoted,
                    changeCount: changeCount
                ))
                return
            }
            self.waitForModifierReleaseAndDispatch(
                remaining: self.modifierReleaseTimeout,
                promoted: promoted,
                changeCount: changeCount,
                completion: completion
            )
        }
        return finish(delivery: .clipboardAndPaste, notice: nil, promoted: promoted, changeCount: changeCount)
    }

    private func waitForModifierReleaseAndDispatch(
        remaining: Duration,
        promoted: String?,
        changeCount: Int,
        completion: @escaping @MainActor (AutoPasteOutcome) -> Void
    ) {
        if !areModifierKeysPressed() {
            let dispatched = dispatcher.dispatchPasteShortcut()
            let outcome = finish(
                delivery: dispatched ? .clipboardAndPaste : .clipboardOnly,
                notice: dispatched ? nil : .pasteDispatchFailed,
                promoted: promoted,
                changeCount: changeCount
            )
            completion(outcome)
            return
        }
        guard remaining > .zero, modifierPollInterval > .zero else {
            let outcome = finish(
                delivery: .clipboardOnly,
                notice: .pasteDispatchFailed,
                promoted: promoted,
                changeCount: changeCount
            )
            completion(outcome)
            return
        }
        let step = min(modifierPollInterval, remaining)
        scheduler(step) { [weak self] in
            guard let self else {
                completion(AutoPasteOutcome(
                    delivery: .clipboardOnly,
                    notice: .pasteDispatchFailed,
                    promotedRelativePath: promoted,
                    changeCount: changeCount
                ))
                return
            }
            self.waitForModifierReleaseAndDispatch(
                remaining: remaining - step,
                promoted: promoted,
                changeCount: changeCount,
                completion: completion
            )
        }
    }

    /// Shows the system Accessibility prompt at most once while the process stays untrusted, so
    /// Sequential Paste repeats fall back without nagging after the first attempt.
    private func promptForAccessibilityTrustIfNeeded() {
        guard !hasPromptedForAccessibilityTrust else { return }
        hasPromptedForAccessibilityTrust = true
        promptForAccessibilityTrust()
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
              let store,
              let snapshot = try? store.config(),
              snapshot.config.history.moveToTopOnPaste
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
