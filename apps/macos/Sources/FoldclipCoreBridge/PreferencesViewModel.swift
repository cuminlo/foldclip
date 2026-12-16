import AppKit
import ApplicationServices
import Observation
import ServiceManagement

/// The five tabs of the Preferences window.
public enum PreferencesTab: String, CaseIterable, Hashable, Sendable {
    case general
    case history
    case shortcuts
    case privacy
    case sync

    public var title: String {
        switch self {
        case .general: "通用"
        case .history: "历史与显示"
        case .shortcuts: "快捷键"
        case .privacy: "隐私与排除"
        case .sync: "同步与存储"
        }
    }

    public var systemImage: String {
        switch self {
        case .general: "gearshape"
        case .history: "clock"
        case .shortcuts: "keyboard"
        case .privacy: "hand.raised"
        case .sync: "externaldrive"
        }
    }
}

/// On-demand display metadata resolved from the local macOS Workspace for a blocked bundle ID.
public struct ResolvedApplicationInfo: Equatable {
    public let bundleIdentifier: String
    public let displayName: String?
    public let icon: NSImage?

    public init(bundleIdentifier: String, displayName: String?, icon: NSImage?) {
        self.bundleIdentifier = bundleIdentifier
        self.displayName = displayName
        self.icon = icon
    }
}

/// `SMAppService.mainApp` behind a protocol so the view model is testable without a bundle.
public protocol LaunchAtLoginControlling: AnyObject {
    var isEnabled: Bool { get }
    func enable() throws
    func disable() throws
}

public final class SystemLaunchAtLoginController: LaunchAtLoginControlling {
    public init() {}

    public var isEnabled: Bool {
        SMAppService.mainApp.status == .enabled
    }

    public func enable() throws {
        try SMAppService.mainApp.register()
    }

    public func disable() throws {
        try SMAppService.mainApp.unregister()
    }
}

/// A recorded combination already belongs to another hotkey group.
public struct ShortcutConflict: Error, Equatable, LocalizedError {
    public let action: HotkeyAction
    public let other: HotkeyAction
    public let shortcut: HotkeyShortcut

    public var errorDescription: String? {
        "「\(other.title)」已占用 \(shortcut.displayString)。"
    }
}

/// Backing state of the Preferences window. Shared limits go through
/// `FoldclipStore.updateConfig` (which writes `config.toml`); device-local toggles go through
/// `LocalPreferencesStore` (UserDefaults). Everything the window shows is derived from the
/// store so an external change to `config.toml` is picked up on the next `load`.
@MainActor
@Observable
public final class PreferencesViewModel {
    public static let accessibilitySettingsURL = URL(
        string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
    )!

    /// Standard Maccy database locations: sandboxed release first, non-sandboxed build fallback.
    public nonisolated static var defaultMaccyDatabaseURLs: [URL] {
        MaccyImporter.defaultDatabaseURLs
    }

    /// Standard Clipy 1.4+ SQLite database location.
    public nonisolated static var defaultClipyDatabaseURLs: [URL] {
        ClipyImporter.defaultDatabaseURLs
    }

    /// Legacy Clipy 1.2.x Realm store location (`default.realm`).
    public nonisolated static var defaultClipyLegacyRealmURLs: [URL] {
        ClipyImporter.defaultLegacyRealmURLs
    }

    public let store: FoldclipStore
    public let preferences: LocalPreferencesStore
    /// Key-down monitor used by the Shortcuts tab while a combination is being recorded.
    public let recorder = ShortcutRecorderMonitor()

    @ObservationIgnored private let launchAtLoginController: LaunchAtLoginControlling
    @ObservationIgnored private let isAccessibilityTrusted: () -> Bool
    @ObservationIgnored private let openURL: (URL) -> Void
    @ObservationIgnored private let copyToPasteboard: (String) -> Void
    /// Called after every shortcut change so `GlobalHotKeyManager` re-registers right away
    /// instead of waiting for its preference observer.
    @ObservationIgnored private let notifyShortcutsChanged: () -> Void
    @ObservationIgnored private let resolveApplication: @MainActor (String) -> ResolvedApplicationInfo
    @ObservationIgnored private let maccyDatabaseCandidates: [URL]
    @ObservationIgnored private let clipyDatabaseCandidates: [URL]
    @ObservationIgnored private let clipyLegacyRealmCandidates: [URL]
    @ObservationIgnored private var isResolvingBlockedApplications = false

    /// Text fields being edited; `appliedConfig` is what `config.toml` last held.
    public var configForm = SharedConfigForm()
    public private(set) var appliedConfig: SyncConfig?
    public private(set) var configWarnings: [ConfigWarning] = []
    public private(set) var localCacheBytes: Int64 = 0
    public private(set) var launchAtLoginEnabled = false
    public private(set) var accessibilityTrusted = false
    /// On-demand app display names and 18×18pt icons for the Privacy tab only.
    public private(set) var resolvedBlockedApplications: [String: ResolvedApplicationInfo] = [:]
    /// Transient feedback for the tab the user just acted on.
    public private(set) var statusMessage: String?
    /// Why the previous Sync Folder switch left data behind, shown until the next switch.
    public private(set) var syncFolderNotice: String?
    public var lastError: String?
    public private(set) var isImporting = false
    public private(set) var lastImportReport: ExternalImportReport?
    public private(set) var importSummaryMessage: String?
    public private(set) var importErrorMessage: String?
    /// Detected Maccy `Storage.sqlite`, if one of the standard locations exists.
    public private(set) var maccyDatabaseURL: URL?
    /// Whether the detected database exists but cannot be read directly, so the picker must authorize access.
    public private(set) var maccyImportNeedsAuthorization = false
    public private(set) var pendingMaccyImport: MaccyImportPreview?
    public var isMaccyImportPresented = false
    public private(set) var lastMaccyImportResult: MaccyImportResult?
    /// Detected Clipy 1.4+ `sqlite.db`, if the standard location exists.
    public private(set) var clipyDatabaseURL: URL?
    /// Whether the detected Clipy database exists but cannot be read directly.
    public private(set) var clipyImportNeedsAuthorization = false
    /// Detected legacy Clipy 1.2.x `default.realm`, when no SQLite database exists.
    public private(set) var clipyLegacyRealmURL: URL?
    public private(set) var pendingClipyImport: ClipyImportPreview?
    public var isClipyImportPresented = false
    public private(set) var lastClipyImportResult: ClipyImportResult?
    /// The group whose last recording collided with another group's shortcut.
    public private(set) var shortcutConflict: ShortcutConflict?
    /// The group currently being recorded by `ShortcutRecorderControl`.
    public var recordingAction: HotkeyAction?

    public init(
        store: FoldclipStore,
        preferences: LocalPreferencesStore,
        launchAtLogin: LaunchAtLoginControlling = SystemLaunchAtLoginController(),
        isAccessibilityTrusted: @escaping () -> Bool = { AXIsProcessTrusted() },
        openURL: @escaping (URL) -> Void = { NSWorkspace.shared.open($0) },
        copyToPasteboard: ((String) -> Void)? = nil,
        notifyShortcutsChanged: @escaping () -> Void = {},
        resolveApplication: @escaping @MainActor (String) -> ResolvedApplicationInfo = PreferencesViewModel.resolveWorkspaceApplication,
        maccyDatabaseCandidates: [URL] = PreferencesViewModel.defaultMaccyDatabaseURLs,
        clipyDatabaseCandidates: [URL] = PreferencesViewModel.defaultClipyDatabaseURLs,
        clipyLegacyRealmCandidates: [URL] = PreferencesViewModel.defaultClipyLegacyRealmURLs
    ) {
        self.store = store
        self.preferences = preferences
        self.launchAtLoginController = launchAtLogin
        self.isAccessibilityTrusted = isAccessibilityTrusted
        self.openURL = openURL
        self.copyToPasteboard = copyToPasteboard ?? { NSPasteboard.general.copyString($0) }
        self.notifyShortcutsChanged = notifyShortcutsChanged
        self.resolveApplication = resolveApplication
        self.maccyDatabaseCandidates = maccyDatabaseCandidates
        self.clipyDatabaseCandidates = clipyDatabaseCandidates
        self.clipyLegacyRealmCandidates = clipyLegacyRealmCandidates
    }

    // MARK: - Lifecycle

    /// Reloads everything the window shows; safe to call every time the window is reopened.
    /// The store's summaries are re-read first so stats match the disk and the Local Cache even
    /// when the change events have not been delivered yet (or `config.toml` changed externally).
    public func load() {
        if store.isEngineOpen {
            store.refresh()
        }
        shortcutConflict = nil
        loadConfig()
        refreshStorage()
        refreshAccessibilityStatus()
        launchAtLoginEnabled = launchAtLoginController.isEnabled
    }

    public func loadConfig() {
        do {
            let snapshot = try store.config()
            configForm = SharedConfigForm(config: snapshot.config)
            appliedConfig = snapshot.config
            configWarnings = snapshot.warnings
        } catch {
            lastError = FoldclipStore.userFacingErrorMessage(for: error)
        }
    }

    public var stats: SyncFolderStats? {
        store.stats
    }

    public func refreshStorage() {
        localCacheBytes = store.localCacheByteCount()
        refreshMaccyImportAvailability()
        refreshClipyImportAvailability()
    }

    public var isMaccyImportAvailable: Bool {
        maccyDatabaseURL != nil
    }

    public var maccyImportPromptMessage: String? {
        pendingMaccyImport.map(Self.formatMaccyImportPrompt)
    }

    /// Refreshes detection of Maccy's default sandboxed and non-sandboxed database locations.
    public func refreshMaccyImportAvailability() {
        let detected = MaccyImporter.detectDatabase(in: maccyDatabaseCandidates)
        maccyDatabaseURL = detected?.url
        maccyImportNeedsAuthorization = detected?.needsAuthorization ?? false
    }

    public var isClipyImportAvailable: Bool {
        clipyDatabaseURL != nil
    }

    public var isClipyLegacyRealmDetected: Bool {
        clipyLegacyRealmURL != nil
    }

    public var clipyImportPromptMessage: String? {
        pendingClipyImport.map(Self.formatClipyImportPrompt)
    }

    /// Refreshes detection of Clipy's SQLite database and legacy Realm store.
    public func refreshClipyImportAvailability() {
        let detected = ClipyImporter.detectDatabase(in: clipyDatabaseCandidates)
        clipyDatabaseURL = detected?.url
        clipyImportNeedsAuthorization = detected?.needsAuthorization ?? false
        clipyLegacyRealmURL = detected == nil
            ? ClipyImporter.detectLegacyRealm(in: clipyLegacyRealmCandidates)
            : nil
    }

    // MARK: - Shared config (config.toml)

    public var isConfigDirty: Bool {
        guard let appliedConfig else { return false }
        return configForm != SharedConfigForm(config: appliedConfig)
    }

    public func updateField(_ field: SharedConfigField, _ text: String) {
        configForm[field] = text
    }

    public func issue(for field: SharedConfigField) -> SharedConfigFormError.Reason? {
        configForm.issues[field]
    }

    /// Validates the form and writes it through `CoreEngine.updateConfig`; the returned
    /// snapshot (including the reloaded `config.toml` warnings) becomes the applied state.
    public func applySharedConfig() throws {
        if appliedConfig == nil {
            loadConfig()
        }
        guard let base = appliedConfig else {
            throw FoldclipStoreError.engineNotOpen
        }
        let snapshot = try store.updateConfig(try configForm.syncConfig(base: base))
        appliedConfig = snapshot.config
        configForm = SharedConfigForm(config: snapshot.config)
        configWarnings = snapshot.warnings
        statusMessage = "共享配置已保存到 config.toml。"
    }

    public func revertSharedConfig() {
        guard let base = appliedConfig else { return }
        configForm = SharedConfigForm(config: base)
    }

    // MARK: - General

    public var syncFolderPath: String? {
        store.syncFolderPath
    }

    public var cacheDirectoryPath: String {
        store.cacheDirectory.path
    }

    /// Switches the Sync Folder; the previous folder is never touched, which the notice spells out.
    public func switchSyncFolder(to url: URL) {
        let previous = store.syncFolderPath
        do {
            try store.switchSyncFolder(to: url.path)
            syncFolderNotice = Self.syncFolderSwitchedNotice(
                to: store.syncFolderPath ?? url.path,
                previous: previous
            )
            statusMessage = nil
            clearImportFeedback()
            loadConfig()
            refreshStorage()
        } catch {
            lastError = FoldclipStore.userFacingErrorMessage(for: error)
        }
    }

    public static func syncFolderSwitchedNotice(to new: String, previous: String?) -> String {
        var notice = "已将同步文件夹切换至 \(new)。"
        if let previous {
            notice += "原目录（\(previous)）中的文件保持原样未动，如需合并请手动复制至新目录。"
        }
        return notice
    }

    /// Uses the core default again (frees the custom path preference).
    public func useDefaultSyncFolder() {
        let previous = store.syncFolderPath
        do {
            try store.switchSyncFolder(to: nil)
            syncFolderNotice = Self.syncFolderSwitchedNotice(
                to: store.syncFolderPath ?? "",
                previous: previous
            )
            clearImportFeedback()
            loadConfig()
            refreshStorage()
        } catch {
            lastError = FoldclipStore.userFacingErrorMessage(for: error)
        }
    }

    public func reconcileNow() throws {
        try store.reconcile()
        store.refresh()
        loadConfig()
        refreshStorage()
        statusMessage = "已完成同步文件夹对账。"
    }

    public func revealSyncFolderInFinder() {
        guard let url = store.syncFolderURL else { return }
        NSWorkspace.shared.activateFileViewerSelecting([url])
    }

    public func setLaunchAtLogin(_ enabled: Bool) {
        do {
            if enabled {
                try launchAtLoginController.enable()
            } else {
                try launchAtLoginController.disable()
            }
        } catch {
            lastError = FoldclipStore.userFacingErrorMessage(for: error)
        }
        launchAtLoginEnabled = launchAtLoginController.isEnabled
    }

    public func refreshAccessibilityStatus() {
        accessibilityTrusted = isAccessibilityTrusted()
    }

    public func openAccessibilitySettings() {
        openURL(Self.accessibilitySettingsURL)
    }

    public func setTheme(_ theme: Theme) {
        preferences.setTheme(theme)
        theme.applyToApplication()
    }

    public var panelPositionMode: PanelPositionMode {
        preferences.preferences.panelPositionMode
    }

    public func setPanelPositionMode(_ mode: PanelPositionMode) {
        preferences.setPanelPositionMode(mode)
    }

    // MARK: - Shortcuts

    public func shortcut(for action: HotkeyAction) -> HotkeyShortcut? {
        preferences.preferences.hotkeys.shortcut(for: action)
    }

    /// The other group already bound to `shortcut`, if any.
    public func shortcutConflicting(with shortcut: HotkeyShortcut, for action: HotkeyAction) -> HotkeyAction? {
        HotkeyAction.allCases.first { candidate in
            candidate != action && preferences.preferences.hotkeys.shortcut(for: candidate) == shortcut
        }
    }

    /// Binds `shortcut` to `action`, refusing a combination another group uses.
    /// Throws `ShortcutConflict` and leaves the bindings untouched when another group uses it.
    public func assignShortcut(_ shortcut: HotkeyShortcut, to action: HotkeyAction) throws {
        if let other = shortcutConflicting(with: shortcut, for: action) {
            let conflict = ShortcutConflict(action: action, other: other, shortcut: shortcut)
            shortcutConflict = conflict
            throw conflict
        }
        shortcutConflict = nil
        preferences.update { $0.hotkeys.setShortcut(shortcut, for: action) }
        notifyShortcutsChanged()
    }

    /// Drops the conflict banner of the Shortcuts tab (shown again on the next collision).
    public func clearShortcutConflict() {
        shortcutConflict = nil
    }

    public func clearShortcut(for action: HotkeyAction) {
        shortcutConflict = nil
        preferences.update { $0.hotkeys.setShortcut(nil, for: action) }
        notifyShortcutsChanged()
    }

    public func restoreDefaultShortcuts() {
        shortcutConflict = nil
        preferences.update { $0.hotkeys = HotkeyBindings() }
        notifyShortcutsChanged()
    }

    // MARK: - Privacy

    public var blockedBundleIdentifiers: [String] {
        preferences.preferences.blockedBundleIdentifiers
    }

    /// Adds one bundle identifier; `false` when it was blank or already blocked.
    @discardableResult
    public func addBlockedBundleIdentifier(_ bundleIdentifier: String) -> Bool {
        let trimmed = bundleIdentifier.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !preferences.isBlocked(bundleIdentifier: trimmed) else {
            return false
        }
        preferences.addBlockedBundleIdentifier(trimmed)
        if isResolvingBlockedApplications {
            resolvedBlockedApplications[trimmed] = resolveApplication(trimmed)
        }
        return true
    }

    public func removeBlockedBundleIdentifier(_ bundleIdentifier: String) {
        preferences.removeBlockedBundleIdentifier(bundleIdentifier)
        resolvedBlockedApplications.removeValue(forKey: bundleIdentifier)
    }

    /// Resolves local app names and 18×18pt icons only while the Privacy tab is open.
    public func resolveBlockedApplications() {
        isResolvingBlockedApplications = true
        let active = Set(blockedBundleIdentifiers)
        for identifier in Array(resolvedBlockedApplications.keys) where !active.contains(identifier) {
            resolvedBlockedApplications.removeValue(forKey: identifier)
        }
        for identifier in blockedBundleIdentifiers where resolvedBlockedApplications[identifier] == nil {
            resolvedBlockedApplications[identifier] = resolveApplication(identifier)
        }
    }

    /// Releases resolved app info and small icon bitmaps when leaving the Privacy tab.
    public func clearResolvedBlockedApplications() {
        isResolvingBlockedApplications = false
        resolvedBlockedApplications.removeAll()
    }

    public static func resolveWorkspaceApplication(bundleIdentifier: String) -> ResolvedApplicationInfo {
        guard let appURL = WorkspaceApplicationResolver.applicationURL(forBundleIdentifier: bundleIdentifier) else {
            return ResolvedApplicationInfo(bundleIdentifier: bundleIdentifier, displayName: nil, icon: nil)
        }
        let resolvedName = WorkspaceApplicationResolver.displayName(forApplicationAt: appURL)

        let iconSize = NSSize(width: 18, height: 18)
        let rawIcon = NSWorkspace.shared.icon(forFile: appURL.path)
        let smallIcon = rasterizedSmallIcon(from: rawIcon, pointSize: iconSize)
        return ResolvedApplicationInfo(bundleIdentifier: bundleIdentifier, displayName: resolvedName, icon: smallIcon)
    }

    private static func rasterizedSmallIcon(from source: NSImage, pointSize: NSSize) -> NSImage {
        let pixelWidth = Int(pointSize.width * 2)
        let pixelHeight = Int(pointSize.height * 2)
        guard let rep = NSBitmapImageRep(
            bitmapDataPlanes: nil,
            pixelsWide: pixelWidth,
            pixelsHigh: pixelHeight,
            bitsPerSample: 8,
            samplesPerPixel: 4,
            hasAlpha: true,
            isPlanar: false,
            colorSpaceName: .deviceRGB,
            bytesPerRow: 0,
            bitsPerPixel: 0
        ) else {
            return NSImage(size: pointSize)
        }
        rep.size = pointSize

        NSGraphicsContext.saveGraphicsState()
        if let context = NSGraphicsContext(bitmapImageRep: rep) {
            NSGraphicsContext.current = context
            context.imageInterpolation = .high
            source.draw(
                in: NSRect(origin: .zero, size: pointSize),
                from: .zero,
                operation: .copy,
                fraction: 1.0
            )
        }
        NSGraphicsContext.restoreGraphicsState()

        let result = NSImage(size: pointSize)
        result.addRepresentation(rep)
        return result
    }

    /// Blocks the applications at `urls` (as picked from an `NSOpenPanel`); returns the
    /// identifiers that were actually added, skipping non-bundles and duplicates.
    @discardableResult
    public func addBlockedApplications(at urls: [URL]) -> [String] {
        var added: [String] = []
        for url in urls {
            guard let identifier = Bundle(url: url)?.bundleIdentifier,
                  addBlockedBundleIdentifier(identifier) else {
                continue
            }
            added.append(identifier)
        }
        return added
    }

    // MARK: - Sync & Storage

    public func rebuildLocalCache() throws {
        try store.rebuildLocalCache()
        loadConfig()
        refreshStorage()
        statusMessage = "已根据同步文件夹重建本机缓存。"
    }

    public func copyGitignoreTemplate() {
        copyToPasteboard(SyncIgnoreTemplates.gitignore)
        statusMessage = "已复制 .gitignore 忽略模板。"
    }

    public func copyStignoreTemplate() {
        copyToPasteboard(SyncIgnoreTemplates.stignore)
        statusMessage = "已复制 .stignore 忽略模板。"
    }

    // MARK: - External Import

    private static let maxImportXMLFileBytes = 32 * 1024 * 1024

    private enum ImportFileError: LocalizedError {
        case fileTooLarge(Int)

        var errorDescription: String? {
            switch self {
            case .fileTooLarge(let limitBytes):
                return "所选 snippets.xml 文件超过大小上限（\(ByteCountFormatter.string(fromByteCount: Int64(limitBytes), countStyle: .file))）。"
            }
        }
    }

    private func clearImportFeedback() {
        lastImportReport = nil
        lastMaccyImportResult = nil
        pendingMaccyImport = nil
        lastClipyImportResult = nil
        pendingClipyImport = nil
        importSummaryMessage = nil
        importErrorMessage = nil
    }

    @discardableResult
    public func importClipySnippetsXML(from url: URL) throws -> ExternalImportReport {
        isImporting = true
        defer { isImporting = false }
        importErrorMessage = nil
        lastError = nil

        do {
            if let fileSize = (try? url.resourceValues(forKeys: [.fileSizeKey]))?.fileSize,
               fileSize > Self.maxImportXMLFileBytes {
                throw ImportFileError.fileTooLarge(Self.maxImportXMLFileBytes)
            }
            let xml = try String(contentsOf: url, encoding: .utf8)
            let report = try store.importExternalBatch(
                ExternalImportRequest(clips: [], snippetGroups: [], clipySnippetsXml: xml)
            )
            lastImportReport = report
            importSummaryMessage = Self.formatImportSummary(report)
            refreshStorage()
            return report
        } catch {
            importSummaryMessage = nil
            importErrorMessage = FoldclipStore.userFacingErrorMessage(for: error)
            throw error
        }
    }

    @discardableResult
    public func prepareMaccyImport(from url: URL? = nil) throws -> MaccyImportPreview {
        let sourceURL = url ?? maccyDatabaseURL
        isImporting = true
        defer { isImporting = false }
        clearImportFeedback()
        lastError = nil

        do {
            guard let sourceURL else {
                throw MaccyImportError.databaseNotFound
            }
            let summary = try MaccyImporter.summary(from: sourceURL)
            let history = try store.config().config.history
            let preview = MaccyImportPreview(
                sourceURL: sourceURL,
                totalEntries: summary.totalEntries,
                pinnedEntries: summary.pinnedEntries,
                historyEntries: summary.historyEntries,
                maxHistoryItems: history.maxItems,
                maxHistoryAgeDays: history.maxAgeDays
            )
            pendingMaccyImport = preview
            return preview
        } catch {
            pendingMaccyImport = nil
            importErrorMessage = FoldclipStore.userFacingErrorMessage(for: error)
            refreshMaccyImportAvailability()
            throw error
        }
    }

    public func cancelMaccyImport() {
        isMaccyImportPresented = false
        pendingMaccyImport = nil
    }

    @discardableResult
    public func confirmMaccyImport() throws -> ExternalImportReport {
        guard let preview = pendingMaccyImport else {
            throw MaccyImportError.noPendingImport
        }
        pendingMaccyImport = nil
        isImporting = true
        defer { isImporting = false }
        importErrorMessage = nil
        lastError = nil

        do {
            let extraction = try MaccyImporter.extract(from: preview.sourceURL)
            let report = try store.importExternalBatch(
                ExternalImportRequest(
                    clips: extraction.clips,
                    snippetGroups: [],
                    clipySnippetsXml: nil
                )
            )
            lastImportReport = report
            lastMaccyImportResult = MaccyImportResult(
                report: report,
                skippedUnsupported: extraction.skippedUnsupported
            )
            importSummaryMessage = Self.formatMaccyImportSummary(
                report,
                skippedUnsupported: extraction.skippedUnsupported
            )
            refreshStorage()
            return report
        } catch {
            lastImportReport = nil
            lastMaccyImportResult = nil
            importSummaryMessage = nil
            importErrorMessage = FoldclipStore.userFacingErrorMessage(for: error)
            refreshMaccyImportAvailability()
            throw error
        }
    }

    @discardableResult
    public func prepareClipyImport(from url: URL? = nil) throws -> ClipyImportPreview {
        let sourceURL = url ?? clipyDatabaseURL
        isImporting = true
        defer { isImporting = false }
        clearImportFeedback()
        lastError = nil

        do {
            guard let sourceURL else {
                throw ClipyImportError.databaseNotFound
            }
            let summary = try ClipyImporter.summary(from: sourceURL)
            let history = try store.config().config.history
            let preview = ClipyImportPreview(
                sourceURL: sourceURL,
                historyEntries: summary.historyEntries,
                snippetGroupCount: summary.snippetGroupCount,
                snippetCount: summary.snippetCount,
                maxHistoryItems: history.maxItems,
                maxHistoryAgeDays: history.maxAgeDays
            )
            pendingClipyImport = preview
            return preview
        } catch {
            pendingClipyImport = nil
            importErrorMessage = FoldclipStore.userFacingErrorMessage(for: error)
            refreshClipyImportAvailability()
            throw error
        }
    }

    public func cancelClipyImport() {
        isClipyImportPresented = false
        pendingClipyImport = nil
    }

    @discardableResult
    public func confirmClipyImport() throws -> ExternalImportReport {
        guard let preview = pendingClipyImport else {
            throw ClipyImportError.noPendingImport
        }
        pendingClipyImport = nil
        isImporting = true
        defer { isImporting = false }
        importErrorMessage = nil
        lastError = nil

        do {
            let extraction = try ClipyImporter.extract(from: preview.sourceURL)
            let report = try store.importExternalBatch(
                ExternalImportRequest(
                    clips: extraction.clips,
                    snippetGroups: extraction.snippetGroups,
                    clipySnippetsXml: nil
                )
            )
            lastImportReport = report
            lastClipyImportResult = ClipyImportResult(
                report: report,
                skippedUnsupported: extraction.skippedUnsupported
            )
            importSummaryMessage = Self.formatClipyImportSummary(
                report,
                skippedUnsupported: extraction.skippedUnsupported
            )
            refreshStorage()
            return report
        } catch {
            lastImportReport = nil
            lastClipyImportResult = nil
            importSummaryMessage = nil
            importErrorMessage = FoldclipStore.userFacingErrorMessage(for: error)
            refreshClipyImportAvailability()
            throw error
        }
    }

    public static func formatClipyImportPrompt(_ preview: ClipyImportPreview) -> String {
        let itemLimit = preview.maxHistoryItems == 0 ? "不限" : "最多 \(preview.maxHistoryItems) 条"
        let ageLimit = preview.maxHistoryAgeDays == 0 ? "不限" : "最多 \(preview.maxHistoryAgeDays) 天"
        var counts = "待导入历史 \(preview.historyEntries) 条"
        if preview.snippetGroupCount > 0 || preview.snippetCount > 0 {
            counts += "，片段分组 \(preview.snippetGroupCount) 个（片段 \(preview.snippetCount) 条）"
        }
        return "\(counts)。当前保留上限：历史条数\(itemLimit)、保留时长\(ageLimit)；超出上限的历史条目将在导入后按保留策略清理。"
    }

    public static func formatMaccyImportPrompt(_ preview: MaccyImportPreview) -> String {
        let itemLimit = preview.maxHistoryItems == 0 ? "不限" : "最多 \(preview.maxHistoryItems) 条"
        let ageLimit = preview.maxHistoryAgeDays == 0 ? "不限" : "最多 \(preview.maxHistoryAgeDays) 天"
        return "待导入 \(preview.totalEntries) 条（历史 \(preview.historyEntries) 条，置顶 \(preview.pinnedEntries) 条）。当前保留上限：历史条数\(itemLimit)、保留时长\(ageLimit)；超出上限的历史条目将在导入后按保留策略清理，置顶条目不受影响。"
    }

    public static func formatImportSummary(_ report: ExternalImportReport) -> String {
        formatImportSummary(report, additionalSkippedCount: 0, skippedLabel: "忽略无效")
    }

    static func formatMaccyImportSummary(
        _ report: ExternalImportReport,
        skippedUnsupported: Int
    ) -> String {
        formatImportSummary(
            report,
            additionalSkippedCount: skippedUnsupported,
            skippedLabel: "跳过"
        )
    }

    static func formatClipyImportSummary(
        _ report: ExternalImportReport,
        skippedUnsupported: Int
    ) -> String {
        formatImportSummary(
            report,
            additionalSkippedCount: skippedUnsupported,
            skippedLabel: "跳过"
        )
    }

    private static func formatImportSummary(
        _ report: ExternalImportReport,
        additionalSkippedCount: Int,
        skippedLabel: String
    ) -> String {
        var parts: [String] = []
        if report.historyClipsImported > 0 {
            parts.append("新增历史 \(report.historyClipsImported) 条")
        }
        if report.pinnedClipsImported > 0 {
            parts.append("新增置顶 \(report.pinnedClipsImported) 条")
        }
        if report.snippetGroupsCreated > 0 {
            parts.append("新建分组 \(report.snippetGroupsCreated) 个")
        }
        if report.snippetGroupsMerged > 0 {
            parts.append("合并分组 \(report.snippetGroupsMerged) 个")
        }
        if report.snippetsImported > 0 {
            parts.append("新增片段 \(report.snippetsImported) 条")
        }
        let deduplicated = report.clipsDeduplicated + report.snippetsDeduplicated
        if deduplicated > 0 {
            parts.append("去重跳过 \(deduplicated) 条")
        }
        let skipped = Int(report.clipsSkipped) + Int(report.snippetsSkipped) + additionalSkippedCount
        if skipped > 0 {
            parts.append("\(skippedLabel) \(skipped) 条")
        }
        if report.historyClipsPrunedByGc > 0 {
            parts.append("保留策略清理 \(report.historyClipsPrunedByGc) 条")
        }
        guard !parts.isEmpty else {
            return "导入完成：未发现可导入的条目。"
        }
        return "导入完成：" + parts.joined(separator: "，") + "。"
    }
}

extension Theme {
    /// Applies the theme to every Foldclip window; `.system` follows the macOS appearance.
    @MainActor
    public func applyToApplication() {
        switch self {
        case .system: NSApplication.shared.appearance = nil
        case .light: NSApplication.shared.appearance = NSAppearance(named: .aqua)
        case .dark: NSApplication.shared.appearance = NSAppearance(named: .darkAqua)
        }
    }
}

extension NSPasteboard {
    fileprivate func copyString(_ text: String) {
        clearContents()
        setString(text, forType: .string)
    }
}
