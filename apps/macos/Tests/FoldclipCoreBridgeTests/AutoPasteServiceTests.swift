import AppKit
import CoreGraphics
import Foundation
import Testing
import FoldclipCoreBridge

@MainActor
@Suite("AutoPasteService")
struct AutoPasteServiceTests {
    private let request = AutoPasteRequest(text: "pasted text", sourceRelativePath: "history/2026-01-01/000000000_deadbeef.txt", isHistoryClip: true)

    private func makeService(
        preferences: LocalPreferencesStore,
        clipboard: RecordingClipboardWriter = RecordingClipboardWriter(),
        isAccessibilityTrusted: @escaping @MainActor () -> Bool = { true },
        promptForAccessibilityTrust: @escaping @MainActor () -> Void = {},
        focusRestorer: FakeFocusRestorer = FakeFocusRestorer(),
        dispatcher: FakePasteDispatcher = FakePasteDispatcher(),
        store: FoldclipStore? = nil,
        areModifierKeysPressed: @escaping @MainActor () -> Bool = { false },
        scheduler: @escaping MainActorScheduler = MainActorSchedulers.immediate,
        dispatchDelay: Duration = .zero,
        modifierPollInterval: Duration = AutoPasteService.defaultModifierPollInterval,
        modifierReleaseTimeout: Duration = AutoPasteService.defaultModifierReleaseTimeout
    ) -> (AutoPasteService, RecordingClipboardWriter, FakeFocusRestorer, FakePasteDispatcher, SelfWriteRegistry) {
        let selfWrites = SelfWriteRegistry()
        let service = AutoPasteService(
            preferences: preferences,
            clipboard: clipboard,
            selfWrites: selfWrites,
            focusRestorer: focusRestorer,
            dispatcher: dispatcher,
            store: store,
            isAccessibilityTrusted: isAccessibilityTrusted,
            promptForAccessibilityTrust: promptForAccessibilityTrust,
            areModifierKeysPressed: areModifierKeysPressed,
            scheduler: scheduler,
            dispatchDelay: dispatchDelay,
            modifierPollInterval: modifierPollInterval,
            modifierReleaseTimeout: modifierReleaseTimeout
        )
        return (service, clipboard, focusRestorer, dispatcher, selfWrites)
    }

    private func makePreferences(
        _ configure: (inout LocalPreferences) -> Void = { $0.autoPasteEnabled = true }
    ) -> LocalPreferencesStore {
        let store = LocalPreferencesStore(defaults: TestFixtures.makeUserDefaults().defaults)
        store.update(configure)
        return store
    }

    @Test("Trusted + enabled: fills clipboard as internal write, restores focus and sends ⌘V")
    func grantedPathPastes() {
        let (service, clipboard, focus, dispatcher, selfWrites) = makeService(preferences: makePreferences())

        let outcome = service.autoPaste(request)

        #expect(outcome.delivery == .clipboardAndPaste)
        #expect(outcome.notice == nil)
        #expect(outcome.promotedRelativePath == nil)
        #expect(clipboard.texts == ["pasted text"])
        #expect(clipboard.markingFlags == [true])
        #expect(selfWrites.isRegistered(outcome.changeCount))
        #expect(focus.restoreCount == 1)
        #expect(dispatcher.dispatchCount == 1)
        #expect(service.lastOutcome == outcome)
    }

    @Test("Without Accessibility permission: clipboard only + notice, no focus change, no ⌘V")
    func untrustedFallsBackToClipboardOnly() {
        let (service, clipboard, focus, dispatcher, _) = makeService(preferences: makePreferences(), isAccessibilityTrusted: { false })

        let outcome = service.autoPaste(request)

        #expect(outcome.delivery == .clipboardOnly)
        #expect(outcome.notice == .accessibilityNotGranted)
        #expect(clipboard.texts == ["pasted text"])
        #expect(clipboard.markingFlags == [true])
        #expect(focus.restoreCount == 0)
        #expect(dispatcher.dispatchCount == 0)
    }

    @Test("Auto-paste disabled: clipboard only + notice even when trusted, without asking for Accessibility")
    func disabledFallsBackToClipboardOnly() {
        var prompts = 0
        let (service, clipboard, focus, dispatcher, _) = makeService(
            preferences: makePreferences { $0.autoPasteEnabled = false },
            promptForAccessibilityTrust: { prompts += 1 }
        )

        let outcome = service.autoPaste(request)

        #expect(outcome.delivery == .clipboardOnly)
        #expect(outcome.notice == .autoPasteDisabled)
        #expect(clipboard.texts == ["pasted text"])
        #expect(focus.restoreCount == 0)
        #expect(dispatcher.dispatchCount == 0)
        #expect(prompts == 0)
    }

    @Test("Without Accessibility permission: the system prompt is shown once per untrusted period")
    func systemPromptShownOncePerUntrustedPeriod() {
        var trusted = false
        var prompts = 0
        let (service, _, _, dispatcher, _) = makeService(
            preferences: makePreferences(),
            isAccessibilityTrusted: { trusted },
            promptForAccessibilityTrust: { prompts += 1 }
        )

        // Panel confirm, then a Sequential Paste trigger: one prompt, every attempt falls back.
        #expect(service.autoPaste(request).notice == .accessibilityNotGranted)
        var completed: [AutoPasteOutcome] = []
        service.sequentialPaste(request, destination: .frontmostApplication) { completed.append($0) }
        #expect(completed.map(\.notice) == [.accessibilityNotGranted])
        #expect(prompts == 1)

        // Granted in System Settings: the next attempt pastes for real, without a restart.
        trusted = true
        #expect(service.autoPaste(request).delivery == .clipboardAndPaste)
        #expect(prompts == 1)

        // Trust revoked again is a new untrusted period: the prompt may show once more.
        trusted = false
        #expect(service.autoPaste(request).notice == .accessibilityNotGranted)
        #expect(prompts == 2)
        #expect(dispatcher.dispatchCount == 1)
    }

    @Test("Only the Accessibility fallback toast offers the「打开系统设置…」action")
    func accessibilityNoticeToastCarriesSettingsAction() {
        #expect(
            AutoPasteNotice.accessibilityNotGranted.toast
                == ToastMessage("已复制 — 请在「系统设置 › 隐私与安全性 › 辅助功能」中允许 Foldclip 以启用自动粘贴", action: .openAccessibilitySettings)
        )
        #expect(AutoPasteNotice.autoPasteDisabled.toast == "已复制到剪贴板")
        #expect(AutoPasteNotice.noFrontmostApplication.toast == "已复制到剪贴板")
        #expect(AutoPasteNotice.pasteDispatchFailed.toast == "已复制 — 请按 ⌘V 粘贴")
        #expect(AutoPasteNotice.missingFiles(count: 2).toast == "有 2 个文件已移动或不存在，已取消粘贴（按 ⌥↵ 可复制路径）")
        #expect(ToastAction.openAccessibilitySettings.title == "打开系统设置…")
    }

    @Test("No application to hand focus back to: clipboard only + notice")
    func noRestorableApplicationFallsBack() {
        let (service, _, focus, dispatcher, _) = makeService(preferences: makePreferences(), focusRestorer: FakeFocusRestorer())
        focus.restoreResult = false

        let outcome = service.autoPaste(request)

        #expect(outcome.delivery == .clipboardOnly)
        #expect(outcome.notice == .noFrontmostApplication)
        #expect(focus.restoreCount == 1)
        #expect(dispatcher.dispatchCount == 0)
    }

    @Test("Dispatch failure is reported through the callback")
    func dispatchFailureReported() {
        let dispatcher = FakePasteDispatcher()
        dispatcher.result = false
        let (service, _, _, _, _) = makeService(preferences: makePreferences(), dispatcher: dispatcher)
        var failures = 0
        service.onDispatchFailure = { failures += 1 }

        #expect(service.autoPaste(request).delivery == .clipboardAndPaste)
        #expect(dispatcher.dispatchCount == 1)
        #expect(failures == 1)
    }

    @Test("Clipboard-only variant (Option+Enter) never touches focus or sends ⌘V")
    func fillClipboardOnlyNeverDispatches() {
        let (service, clipboard, focus, dispatcher, selfWrites) = makeService(preferences: makePreferences())

        let outcome = service.fillClipboardOnly(request)

        #expect(outcome.delivery == .clipboardOnly)
        #expect(outcome.notice == nil)
        #expect(clipboard.texts == ["pasted text"])
        #expect(clipboard.markingFlags == [true])
        #expect(selfWrites.isRegistered(outcome.changeCount))
        #expect(focus.restoreCount == 0)
        #expect(dispatcher.dispatchCount == 0)
    }

    @Test("The paste keystroke goes through the scheduler after the configured delay")
    func dispatchGoesThroughScheduler() {
        var scheduledDelay: Duration?
        var scheduledBody: (@MainActor () -> Void)?
        let dispatcher = FakePasteDispatcher()
        let service = AutoPasteService(
            preferences: makePreferences(),
            clipboard: RecordingClipboardWriter(),
            selfWrites: SelfWriteRegistry(),
            focusRestorer: FakeFocusRestorer(),
            dispatcher: dispatcher,
            store: nil,
            isAccessibilityTrusted: { true },
            scheduler: { delay, body in
                scheduledDelay = delay
                scheduledBody = body
            },
            dispatchDelay: .milliseconds(35)
        )

        service.autoPaste(request)
        #expect(scheduledDelay == .milliseconds(35))
        #expect(dispatcher.dispatchCount == 0)

        scheduledBody?()
        #expect(dispatcher.dispatchCount == 1)
        #expect(AutoPasteService.defaultDispatchDelay == .milliseconds(40))
    }

    @Test("History clips are promoted after paste when the preference is on")
    func promotesHistoryClip() async throws {
        let root = try TestFixtures.makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(at: root) }
        let preferences = try makePreferencesWithStore(root)
        let store = try FoldclipStore(preferencesStore: preferences, cacheDirectory: root.appendingPathComponent("cache", isDirectory: true))
        let older = try store.writeText("older")
        try store.writeText("newer")
        guard case let .written(olderClip) = older else {
            Issue.record("expected written")
            return
        }
        let (service, _, _, _, _) = makeService(preferences: preferences, store: store)

        let outcome = service.autoPaste(AutoPasteRequest(text: "older", sourceRelativePath: olderClip.relativePath, isHistoryClip: true))
        // Promotion moves the file to the newest timestamp path, so the clip's address changes.
        let promotedPath = try #require(outcome.promotedRelativePath)
        #expect(promotedPath.hasPrefix("history/"))
        #expect(promotedPath != olderClip.relativePath)
        store.refresh()
        #expect(store.overview?.visibleHistory.first?.relativePath == promotedPath)
        #expect(store.overview?.visibleHistory.first?.previewText == "older")
        #expect(store.overview?.visibleHistory.count == 2)

        // The old path is gone, so asking again by it is a no-op; Snippets are never promoted.
        #expect(service.autoPaste(AutoPasteRequest(text: "older", sourceRelativePath: olderClip.relativePath, isHistoryClip: true)).promotedRelativePath == nil)
        let snippetRequest = AutoPasteRequest(text: "snippet", sourceRelativePath: "snippets/work/links/abc.txt", isHistoryClip: false)
        #expect(service.autoPaste(snippetRequest).promotedRelativePath == nil)

        // The plain-clipboard variant (Option+Enter) promotes as well. Promotion timestamps have
        // millisecond resolution, so let the clock advance past the previous promotion.
        try await Task.sleep(for: .milliseconds(5))
        let filled = service.fillClipboardOnly(AutoPasteRequest(text: "older", sourceRelativePath: promotedPath, isHistoryClip: true))
        #expect(filled.promotedRelativePath?.hasPrefix("history/") == true)
        store.refresh()
        #expect(store.overview?.visibleHistory.first?.previewText == "older")
    }

    @Test("Promotion is skipped when the shared config disables move_to_top_on_paste")
    func promotionOptional() throws {
        let root = try TestFixtures.makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(at: root) }
        let preferences = try makePreferencesWithStore(root)
        let store = try FoldclipStore(preferencesStore: preferences, cacheDirectory: root.appendingPathComponent("cache", isDirectory: true))
        var config = try store.config().config
        config.history.moveToTopOnPaste = false
        _ = try store.updateConfig(config)
        let written = try store.writeText("clip")
        guard case let .written(clip) = written else {
            Issue.record("expected written")
            return
        }
        let (service, _, _, _, _) = makeService(preferences: preferences, store: store)

        let outcome = service.autoPaste(AutoPasteRequest(text: "clip", sourceRelativePath: clip.relativePath, isHistoryClip: true))
        #expect(outcome.promotedRelativePath == nil)
        #expect(outcome.delivery == .clipboardAndPaste)
    }

    @Test("File Clip autoPaste verifies all targets exist, blocks when any is missing, and Option+Enter outputs plain-text paths")
    func fileClipPasteValidationAndOptionEnter() throws {
        let root = try TestFixtures.makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(at: root) }

        let existingA = root.appendingPathComponent("a.txt")
        let existingB = root.appendingPathComponent("b.txt")
        try Data("a".utf8).write(to: existingA)
        try Data("b".utf8).write(to: existingB)
        let missingC = root.appendingPathComponent("missing.txt")

        let (service, clipboard, focus, dispatcher, selfWrites) = makeService(preferences: makePreferences())

        // 1. All files present: writes file URLs + fallback plain text, marks internal, and pastes.
        let validRequest = AutoPasteRequest(
            text: "\(existingA.path)\n\(existingB.path)",
            sourceRelativePath: "local/file/abcd",
            isHistoryClip: true,
            filePaths: [existingA.path, existingB.path]
        )
        let okOutcome = service.autoPaste(validRequest)
        #expect(okOutcome.delivery == .clipboardAndPaste)
        #expect(okOutcome.notice == nil)
        #expect(clipboard.fileURLBatches == [[existingA, existingB]])
        #expect(clipboard.fileFallbackTexts == ["\(existingA.path)\n\(existingB.path)"])
        #expect(clipboard.markingFlags == [true])
        #expect(selfWrites.isRegistered(okOutcome.changeCount))
        #expect(focus.restoreCount == 1)
        #expect(dispatcher.dispatchCount == 1)

        // 2. Multi-file with one missing file: strictly blocked before touching clipboard or dispatching ⌘V.
        let partialMissingRequest = AutoPasteRequest(
            text: "\(existingA.path)\n\(missingC.path)",
            sourceRelativePath: "local/file/ef01",
            isHistoryClip: true,
            filePaths: [existingA.path, missingC.path]
        )
        let blockedOutcome = service.autoPaste(partialMissingRequest)
        #expect(blockedOutcome.delivery == .blocked)
        #expect(blockedOutcome.notice == .missingFiles(count: 1))
        #expect(clipboard.fileURLBatches.count == 1)
        #expect(clipboard.texts.isEmpty)
        #expect(focus.restoreCount == 1)
        #expect(dispatcher.dispatchCount == 1)

        // 3. Option+Enter (fillClipboardOnly) writes newline-joined paths even when targets are missing.
        let optionOutcome = service.fillClipboardOnly(partialMissingRequest)
        #expect(optionOutcome.delivery == .clipboardOnly)
        #expect(optionOutcome.notice == nil)
        #expect(clipboard.texts == ["\(existingA.path)\n\(missingC.path)"])
        #expect(selfWrites.isRegistered(optionOutcome.changeCount))
        #expect(dispatcher.dispatchCount == 1)
    }

    @Test("sequentialPaste never promotes and reports the dispatch outcome through the completion")
    func sequentialPasteOutcomeAndNoPromotion() throws {
        let root = try TestFixtures.makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(at: root) }
        let preferences = try makePreferencesWithStore(root)
        let store = try FoldclipStore(preferencesStore: preferences, cacheDirectory: root.appendingPathComponent("cache", isDirectory: true))
        let older = try store.writeText("older")
        try store.writeText("newer")
        guard case let .written(olderClip) = older else {
            Issue.record("expected written")
            return
        }
        let (service, clipboard, focus, dispatcher, _) = makeService(preferences: preferences, store: store)

        var completed: [AutoPasteOutcome] = []
        service.sequentialPaste(
            AutoPasteRequest(text: "older", sourceRelativePath: olderClip.relativePath, isHistoryClip: true),
            destination: .rememberedApplication
        ) { completed.append($0) }

        #expect(completed.count == 1)
        #expect(completed[0].delivery == .clipboardAndPaste)
        #expect(completed[0].notice == nil)
        #expect(completed[0].promotedRelativePath == nil)
        #expect(clipboard.texts == ["older"])
        #expect(clipboard.markingFlags == [true])
        #expect(focus.restoreCount == 1)
        #expect(dispatcher.dispatchCount == 1)
        store.refresh()
        #expect(store.overview?.visibleHistory.map(\.previewText) == ["newer", "older"])
    }

    @Test("sequentialPaste reports a failed ⌘V dispatch as clipboard-only without promoting")
    func sequentialPasteReportsDispatchFailure() {
        let (service, _, _, dispatcher, _) = makeService(preferences: makePreferences())
        dispatcher.result = false
        var completed: [AutoPasteOutcome] = []

        service.sequentialPaste(request, destination: .rememberedApplication) { completed.append($0) }

        #expect(dispatcher.dispatchCount == 1)
        #expect(completed.count == 1)
        #expect(completed[0].delivery == .clipboardOnly)
        #expect(completed[0].notice == .pasteDispatchFailed)
        #expect(completed[0].promotedRelativePath == nil)
    }

    @Test("sequentialPaste with a clipboardOnly destination fills the clipboard only and never restores focus or sends ⌘V")
    func sequentialPasteWithoutDispatch() {
        let (service, clipboard, focus, dispatcher, selfWrites) = makeService(preferences: makePreferences())
        var completed: [AutoPasteOutcome] = []

        service.sequentialPaste(request, destination: .clipboardOnly) { completed.append($0) }

        #expect(completed.count == 1)
        #expect(completed[0].delivery == .clipboardOnly)
        #expect(completed[0].notice == .noFrontmostApplication)
        #expect(clipboard.texts == ["pasted text"])
        #expect(selfWrites.isRegistered(completed[0].changeCount))
        #expect(focus.restoreCount == 0)
        #expect(dispatcher.dispatchCount == 0)
    }

    @Test("sequentialPaste with a clipboardOnly destination keeps File Clip file URLs and plain-text fallback")
    func sequentialPasteFileURLs() throws {
        let root = try TestFixtures.makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(at: root) }
        let fileA = root.appendingPathComponent("a.txt")
        try Data("a".utf8).write(to: fileA)
        let (service, clipboard, _, _, _) = makeService(preferences: makePreferences())
        var completed: [AutoPasteOutcome] = []

        service.sequentialPaste(
            AutoPasteRequest(text: fileA.path, sourceRelativePath: "local/file/1", isHistoryClip: true, filePaths: [fileA.path]),
            destination: .clipboardOnly
        ) { completed.append($0) }

        #expect(clipboard.fileURLBatches == [[fileA]])
        #expect(clipboard.fileFallbackTexts == [fileA.path])
        #expect(completed.count == 1)
    }

    @Test("sequentialPaste to the frontmost application dispatches ⌘V without restoring remembered focus")
    func sequentialPasteToFrontmostApplication() {
        let (service, _, focus, dispatcher, _) = makeService(preferences: makePreferences())
        var completed: [AutoPasteOutcome] = []

        service.sequentialPaste(request, destination: .frontmostApplication) { completed.append($0) }

        #expect(focus.restoreCount == 0)
        #expect(dispatcher.dispatchCount == 1)
        #expect(completed.count == 1)
        #expect(completed[0].delivery == .clipboardAndPaste)
        #expect(completed[0].notice == nil)
    }

    @Test("PasteKeystrokeDispatcher isolates synthetic ⌘V from live hardware modifiers using privateState")
    func dispatcherUsesPrivateEventSourceState() {
        #expect(PasteKeystrokeDispatcher.eventSourceStateID == .privateState)
    }

    @Test("Tracked modifier flags cover Command, Option, Control and Shift while excluding Caps Lock")
    func trackedModifierFlagsExcludeCapsLock() {
        let flags = AutoPasteService.trackedModifierFlags
        #expect(flags.contains(.maskCommand))
        #expect(flags.contains(.maskAlternate))
        #expect(flags.contains(.maskControl))
        #expect(flags.contains(.maskShift))
        #expect(!flags.contains(.maskAlphaShift))
    }

    @Test("sequentialPaste dispatches immediately after dispatchDelay when modifiers are already released")
    func sequentialPasteDispatchesWhenModifiersAlreadyReleased() {
        var scheduledDelays: [Duration] = []
        var pending: [() -> Void] = []
        let (service, _, _, dispatcher, _) = makeService(
            preferences: makePreferences(),
            areModifierKeysPressed: { false },
            scheduler: { delay, body in
                scheduledDelays.append(delay)
                pending.append(body)
            },
            dispatchDelay: .milliseconds(40),
            modifierPollInterval: .milliseconds(15),
            modifierReleaseTimeout: .milliseconds(60)
        )
        var completed: [AutoPasteOutcome] = []

        service.sequentialPaste(request, destination: .frontmostApplication) { completed.append($0) }
        #expect(scheduledDelays == [.milliseconds(40)])
        #expect(dispatcher.dispatchCount == 0)

        let body = pending.removeFirst()
        body()

        #expect(pending.isEmpty)
        #expect(scheduledDelays == [.milliseconds(40)])
        #expect(dispatcher.dispatchCount == 1)
        #expect(completed.count == 1)
        #expect(completed[0].delivery == .clipboardAndPaste)
        #expect(completed[0].notice == nil)
    }

    @Test("sequentialPaste waits until modifiers are released before dispatching ⌘V", arguments: [SequentialPasteDestination.frontmostApplication, .rememberedApplication])
    func sequentialPasteWaitsForModifierRelease(destination: SequentialPasteDestination) {
        var scheduledDelays: [Duration] = []
        var pending: [() -> Void] = []
        var modifiersPressed = true
        let (service, _, focus, dispatcher, _) = makeService(
            preferences: makePreferences(),
            areModifierKeysPressed: { modifiersPressed },
            scheduler: { delay, body in
                scheduledDelays.append(delay)
                pending.append(body)
            },
            dispatchDelay: .milliseconds(40),
            modifierPollInterval: .milliseconds(15),
            modifierReleaseTimeout: .milliseconds(100)
        )
        var completed: [AutoPasteOutcome] = []

        service.sequentialPaste(request, destination: destination) { completed.append($0) }
        #expect(focus.restoreCount == (destination == .rememberedApplication ? 1 : 0))
        #expect(scheduledDelays == [.milliseconds(40)])

        // Initial delay fires while modifiers are still pressed -> polls at modifierPollInterval.
        pending.removeFirst()()
        #expect(dispatcher.dispatchCount == 0)
        #expect(completed.isEmpty)
        #expect(scheduledDelays.last == .milliseconds(15))

        // First poll fires while modifiers are still pressed -> polls again.
        pending.removeFirst()()
        #expect(dispatcher.dispatchCount == 0)
        #expect(completed.isEmpty)
        #expect(scheduledDelays.last == .milliseconds(15))

        // Modifiers are released before the next poll fires -> dispatches ⌘V immediately.
        modifiersPressed = false
        pending.removeFirst()()
        #expect(pending.isEmpty)
        #expect(scheduledDelays == [.milliseconds(40), .milliseconds(15), .milliseconds(15)])
        #expect(dispatcher.dispatchCount == 1)
        #expect(completed.count == 1)
        #expect(completed[0].delivery == .clipboardAndPaste)
        #expect(completed[0].notice == nil)
        #expect(service.lastOutcome == completed[0])
    }

    @Test("sequentialPaste times out without dispatching ⌘V when modifiers stay pressed")
    func sequentialPasteTimesOutWhenModifiersStayPressed() {
        var scheduledDelays: [Duration] = []
        var pending: [() -> Void] = []
        let (service, _, _, dispatcher, _) = makeService(
            preferences: makePreferences(),
            areModifierKeysPressed: { true },
            scheduler: { delay, body in
                scheduledDelays.append(delay)
                pending.append(body)
            },
            dispatchDelay: .milliseconds(40),
            modifierPollInterval: .milliseconds(20),
            modifierReleaseTimeout: .milliseconds(50)
        )
        var completed: [AutoPasteOutcome] = []

        service.sequentialPaste(request, destination: .frontmostApplication) { completed.append($0) }
        while !pending.isEmpty {
            pending.removeFirst()()
        }

        // Initial 40 ms delay, then 20 + 20 + 10 ms polls exhausting the 50 ms budget.
        #expect(scheduledDelays == [.milliseconds(40), .milliseconds(20), .milliseconds(20), .milliseconds(10)])
        #expect(dispatcher.dispatchCount == 0)
        #expect(completed.count == 1)
        #expect(completed[0].delivery == .clipboardOnly)
        #expect(completed[0].notice == .pasteDispatchFailed)
        #expect(service.lastOutcome == completed[0])
    }

    @Test("autoPaste from the panel does not wait for modifier release")
    func autoPasteDoesNotWaitForModifiers() {
        var modifierChecks = 0
        var scheduledDelays: [Duration] = []
        let (service, _, focus, dispatcher, _) = makeService(
            preferences: makePreferences(),
            areModifierKeysPressed: {
                modifierChecks += 1
                return true
            },
            scheduler: { delay, body in
                scheduledDelays.append(delay)
                body()
            },
            dispatchDelay: .milliseconds(40)
        )

        let outcome = service.autoPaste(request)

        #expect(modifierChecks == 0)
        #expect(scheduledDelays == [.milliseconds(40)])
        #expect(focus.restoreCount == 1)
        #expect(dispatcher.dispatchCount == 1)
        #expect(outcome.delivery == .clipboardAndPaste)
        #expect(outcome.notice == nil)
    }

    private func makePreferencesWithStore(_ root: URL, _ configure: (inout LocalPreferences) -> Void = { _ in }) throws -> LocalPreferencesStore {
        let syncFolder = root.appendingPathComponent("sync", isDirectory: true)
        try FileManager.default.createDirectory(at: syncFolder, withIntermediateDirectories: true)
        let preferences = LocalPreferencesStore(defaults: TestFixtures.makeUserDefaults().defaults)
        preferences.update {
            $0.customSyncFolderPath = syncFolder.path
            $0.autoPasteEnabled = true
            configure(&$0)
        }
        return preferences
    }

    @Test("WorkspaceFocusRestorer retains the exact running app instance and clears stale targets when Foldclip itself is frontmost")
    func workspaceFocusRestorerRetainsInstanceAndClearsWhenSelfIsFrontmost() {
        let currentApp = NSRunningApplication.current
        var activatedApps: [NSRunningApplication] = []
        let restorer = WorkspaceFocusRestorer(
            currentProcessIdentifier: -1,
            currentBundleIdentifier: "com.foldclip.test.other",
            activateApplication: { app in
                activatedApps.append(app)
                return true
            }
        )

        restorer.rememberFrontmostRunningApplication(currentApp)
        #expect(restorer.rememberedApplication === currentApp)
        #expect(restorer.restoreFrontmostApplication())
        #expect(activatedApps.count == 1)
        #expect(activatedApps[0] === currentApp)

        // When Foldclip itself becomes frontmost (same PID), any stale remembered target is cleared.
        let selfAwareRestorer = WorkspaceFocusRestorer(
            currentProcessIdentifier: currentApp.processIdentifier,
            currentBundleIdentifier: "com.foldclip.app",
            activateApplication: { app in
                activatedApps.append(app)
                return true
            }
        )
        let finderOrOther = NSWorkspace.shared.runningApplications.first {
            $0.processIdentifier != currentApp.processIdentifier && $0.bundleIdentifier != "com.foldclip.app"
        }
        if let finderOrOther {
            selfAwareRestorer.rememberFrontmostRunningApplication(finderOrOther)
            #expect(selfAwareRestorer.rememberedApplication === finderOrOther)
        }
        selfAwareRestorer.rememberFrontmostRunningApplication(currentApp)
        #expect(selfAwareRestorer.rememberedApplication == nil)
        #expect(!selfAwareRestorer.restoreFrontmostApplication())

        // Nil frontmost application also clears stale target.
        if let finderOrOther {
            selfAwareRestorer.rememberFrontmostRunningApplication(finderOrOther)
            #expect(selfAwareRestorer.rememberedApplication === finderOrOther)
        }
        selfAwareRestorer.rememberFrontmostApplication(nil)
        #expect(selfAwareRestorer.rememberedApplication == nil)
    }
}
