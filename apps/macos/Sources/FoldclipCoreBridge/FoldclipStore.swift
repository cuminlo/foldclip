import AppKit
import Foundation
import Observation
import UniformTypeIdentifiers

public enum FoldclipStoreError: LocalizedError, Equatable {
    case engineNotOpen

    public var errorDescription: String? {
        switch self {
        case .engineNotOpen:
            return "同步文件夹尚未打开。"
        }
    }
}

/// A Snippet conflict copy the core detected in the Sync Folder.
public struct SnippetConflictNotice: Equatable, Hashable, Sendable {
    public var relativePath: String
    public var message: String

    public init(relativePath: String, message: String) {
        self.relativePath = relativePath
        self.message = message
    }
}

/// Bounded in-memory cache of image clip payloads (keyed by relative path, FIFO eviction).
final class ImageDataCache {
    private var storage: [String: Data] = [:]
    private var insertionOrder: [String] = []
    private(set) var byteCount = 0
    let byteLimit: Int

    init(byteLimit: Int = 64 << 20) {
        self.byteLimit = byteLimit
    }

    var count: Int {
        storage.count
    }

    func data(for key: String) -> Data? {
        storage[key]
    }

    func store(_ data: Data, for key: String) {
        if let existing = storage[key] {
            byteCount -= existing.count
            insertionOrder.removeAll { $0 == key }
        }
        storage[key] = data
        insertionOrder.append(key)
        byteCount += data.count
        while byteCount > byteLimit, let oldest = insertionOrder.first {
            insertionOrder.removeFirst()
            byteCount -= storage.removeValue(forKey: oldest)?.count ?? 0
        }
    }

    func removeAll() {
        storage.removeAll()
        insertionOrder.removeAll(keepingCapacity: true)
        byteCount = 0
    }
}

/// Forwards `CoreEvent`s from core threads to the main actor in coalesced batches.
/// `onEvent` only buffers and schedules, so it returns in microseconds.
final class CoreEventRelay: CoreEventListener, @unchecked Sendable {
    private let lock = NSLock()
    private var pending: [CoreEvent] = []
    private var isFlushScheduled = false
    /// Set once, before any engine is opened with this relay.
    var consume: (@MainActor ([CoreEvent]) -> Void)?

    func onEvent(event: CoreEvent) throws {
        lock.lock()
        pending.append(event)
        let shouldSchedule = !isFlushScheduled
        isFlushScheduled = true
        lock.unlock()
        if shouldSchedule {
            Task { @MainActor [weak self] in
                self?.flush()
            }
        }
    }

    @MainActor
    private func flush() {
        lock.lock()
        let batch = pending
        pending.removeAll(keepingCapacity: true)
        isFlushScheduled = false
        lock.unlock()
        guard !batch.isEmpty else { return }
        consume?(batch)
    }
}

/// Main-actor façade over `CoreEngine` for the macOS app.
///
/// All Sync Folder access goes through the engine: this type never scans or parses the folder
/// itself. It owns the fixed Local Cache directory, resolves the Sync Folder path through the
/// FFI, initializes everything on first launch, and keeps read-only summary state that the UI
/// observes.
@MainActor
@Observable
public final class FoldclipStore {
    /// `~/Library/Caches/com.foldclip.app/` — never inside the Sync Folder.
    nonisolated public static let defaultCacheDirectory: URL = {
        let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first!
        return caches.appendingPathComponent("com.foldclip.app", isDirectory: true)
    }()

    nonisolated public static let defaultInactivityThreshold: TimeInterval = 15

    public let cacheDirectory: URL
    public let preferencesStore: LocalPreferencesStore

    // Read-only summary state for the UI.
    public private(set) var overview: HistoryOverview?
    public private(set) var stats: SyncFolderStats?
    public private(set) var snippetGroups: [SnippetGroup] = []
    public private(set) var snippets: [Snippet] = []
    public private(set) var enabledSnippetGroups: [SnippetGroup] = []
    public private(set) var enabledSnippetSummaries: [SnippetSummary] = []
    public private(set) var snippetConflicts: [SnippetConflictNotice] = []
    public private(set) var configWarnings: [ConfigWarning] = []
    public private(set) var lastError: String?
    public private(set) var lastMemoryTrimDate: Date?
    public private(set) var cachedImageCount = 0

    /// Called on the main actor for each runtime external addition candidate emitted by core.
    @ObservationIgnored
    public var onSyncAutoCopyCandidate: ((_ relativePath: String, _ createdAtMs: Int64, _ kind: ClipKind) -> Void)?
    @ObservationIgnored private var engine: CoreEngine?
    @ObservationIgnored private let eventRelay = CoreEventRelay()
    @ObservationIgnored private let imageCache = ImageDataCache()
    @ObservationIgnored private let thumbnailCache = NSCache<NSString, NSImage>()
    @ObservationIgnored private let fileIconCache = NSCache<NSString, NSImage>()
    @ObservationIgnored private var pendingRefreshTask: Task<Void, Never>?
    @ObservationIgnored private var needsOverviewRefresh = false
    @ObservationIgnored private var needsSnippetRefresh = false
    @ObservationIgnored private let inactivityThreshold: TimeInterval
    @ObservationIgnored private var inactivityTask: Task<Void, Never>?
    @ObservationIgnored private var isPanelVisible = false
    @ObservationIgnored private var isApplicationActive = false
    @ObservationIgnored private var snippetBodyByPath: [String: String] = [:]

    public var isEngineOpen: Bool {
        engine != nil
    }

    /// Absolute path of the Sync Folder currently open (no trailing separator), or `nil` when
    /// the engine is closed.
    public var syncFolderPath: String? {
        guard let engine else { return nil }
        return Self.displayPath(engine.syncFolderPath())
    }

    /// The core reports roots with a trailing separator; preferences and UI never carry one.
    nonisolated static func displayPath(_ path: String) -> String {
        var path = path
        while path.count > 1 && path.hasSuffix("/") {
            path.removeLast()
        }
        return path
    }

    /// Opens the Sync Folder selected in `preferencesStore` (auto-initializing it on first
    /// launch) with the Local Cache under `cacheDirectory`.
    public init(
        preferencesStore: LocalPreferencesStore,
        cacheDirectory: URL = FoldclipStore.defaultCacheDirectory,
        inactivityThreshold: TimeInterval = FoldclipStore.defaultInactivityThreshold
    ) throws {
        self.preferencesStore = preferencesStore
        self.cacheDirectory = cacheDirectory
        self.inactivityThreshold = inactivityThreshold
        thumbnailCache.countLimit = 400
        fileIconCache.countLimit = 200
        eventRelay.consume = { [weak self] events in
            self?.handle(events)
        }
        try open()
    }

    deinit {
        inactivityTask?.cancel()
        pendingRefreshTask?.cancel()
    }

    // MARK: - Lifecycle

    /// Opens the engine at the configured Sync Folder. No-op when already open.
    public func open() throws {
        guard engine == nil else { return }
        let path = try resolveSyncFolderPath(explicit: preferencesStore.preferences.customSyncFolderPath)
        try reopen(syncFolderPath: path, restoring: nil)
    }

    /// Stops the watcher and releases the engine. Call at application termination.
    public func shutdown() {
        inactivityTask?.cancel()
        inactivityTask = nil
        pendingRefreshTask?.cancel()
        pendingRefreshTask = nil
        engine?.close()
        engine = nil
        imageCache.removeAll()
        thumbnailCache.removeAllObjects()
        fileIconCache.removeAllObjects()
        snippetBodyByPath.removeAll()
        cachedImageCount = 0
    }

    /// Switches to another Sync Folder: closes the engine, wipes the Local Cache, then opens
    /// the new folder (which runs a full Reconcile). The previous folder is left untouched.
    /// Passing `nil` returns to the core's default folder.
    public func switchSyncFolder(to path: String?) throws {
        let customPath = path.flatMap(LocalPreferences.normalizeSyncFolderPath)
        let target = try resolveSyncFolderPath(explicit: customPath)
        let previous = engine?.syncFolderPath()
        if FoldclipStore.displayPath(target) != previous.map(FoldclipStore.displayPath) {
            try reopen(syncFolderPath: target, restoring: previous)
        }
        preferencesStore.setCustomSyncFolderPath(customPath)
    }

    /// Closes the engine, wipes the Local Cache and re-opens the same Sync Folder so the next
    /// Reconcile rebuilds `index.db` and thumbnails from scratch.
    public func rebuildLocalCache() throws {
        guard let current = engine?.syncFolderPath() else {
            throw FoldclipStoreError.engineNotOpen
        }
        try reopen(syncFolderPath: current, restoring: nil)
    }

    /// Drops every image in memory and asks the core to trim its own caches.
    public func trimMemory() {
        imageCache.removeAll()
        cachedImageCount = 0
        thumbnailCache.removeAllObjects()
        fileIconCache.removeAllObjects()
        do {
            try engine?.trimMemory()
        } catch {
            lastError = describe(error)
        }
        lastMemoryTrimDate = Date()
    }

    // MARK: - Inactivity memory governance

    public func notePanelShown() {
        isPanelVisible = true
        updateInactivityTimer()
    }

    public func notePanelHidden() {
        isPanelVisible = false
        updateInactivityTimer()
    }

    public func noteApplicationBecameActive() {
        isApplicationActive = true
        updateInactivityTimer()
    }

    public func noteApplicationBecameInactive() {
        isApplicationActive = false
        updateInactivityTimer()
    }

    /// When neither the panel is visible nor the app active for longer than the threshold,
    /// image caches and core memory are trimmed.
    private func updateInactivityTimer() {
        if isPanelVisible || isApplicationActive {
            inactivityTask?.cancel()
            inactivityTask = nil
            return
        }
        guard inactivityTask == nil else { return }
        inactivityTask = Task { @MainActor [weak self] in
            guard let self else { return }
            let threshold = self.inactivityThreshold
            try? await Task.sleep(for: .seconds(threshold))
            guard !Task.isCancelled else { return }
            self.inactivityTask = nil
            self.trimMemory()
        }
    }

    // MARK: - Recording

    /// Records a capture produced by `PasteboardFilter`.
    @discardableResult
    public func capture(_ capture: PasteboardCapture) throws -> ClipWriteOutcome {
        let signpost = PerfSignposts.beginCapture()
        defer { PerfSignposts.endCapture(signpost) }
        switch capture {
        case .text(let text, let sidecar):
            return try writeText(text, sidecar: sidecar)
        case .image(let png, let sidecar):
            return try writeImage(pngData: png, sidecar: sidecar)
        case .files(let paths, let sidecar):
            return try writeFiles(paths, sidecar: sidecar)
        }
    }

    @discardableResult
    public func writeText(_ text: String, sidecar: SidecarOption = .disabled) throws -> ClipWriteOutcome {
        try requireEngine().writeTextClip(text: text, options: WriteClipOptions(createdAtMs: nil, sidecar: sidecar))
    }

    @discardableResult
    public func writeImage(pngData: Data, sidecar: SidecarOption = .disabled) throws -> ClipWriteOutcome {
        try requireEngine().writeImageClip(bytes: pngData, options: WriteClipOptions(createdAtMs: nil, sidecar: sidecar))
    }

    @discardableResult
    public func writeFiles(_ paths: [String], sidecar: SidecarOption = .disabled) throws -> ClipWriteOutcome {
        try requireEngine().writeFileClip(paths: paths, options: WriteClipOptions(createdAtMs: nil, sidecar: sidecar))
    }

    @discardableResult
    public func pin(relativePath: String) throws -> MovedClip {
        try requireEngine().pinClip(relativePath: relativePath)
    }

    @discardableResult
    public func unpin(relativePath: String) throws -> MovedClip {
        try requireEngine().unpinClip(relativePath: relativePath)
    }

    @discardableResult
    public func promoteHistoryClip(relativePath: String) throws -> PromoteClipOutcome {
        try requireEngine().promoteHistoryClip(relativePath: relativePath)
    }

    public func delete(relativePath: String) throws {
        try requireEngine().deleteClip(relativePath: relativePath)
    }

    @discardableResult
    public func clearHistory() throws -> ClearHistoryReport {
        try requireEngine().clearHistory()
    }

    // MARK: - Queries

    public func foldGroupClips(groupIndex: UInt32) throws -> [ClipSummary] {
        try requireEngine().foldGroupClips(groupIndex: groupIndex)
    }

    /// Every History Clip newest first, beyond the visible page (Pinned Clips and Snippets excluded).
    public func allHistoryClips() throws -> [ClipSummary] {
        try requireEngine().allHistoryClips()
    }

    /// Searches clips; Snippets are included only when the preference is on.
    public func search(_ query: String, limit: UInt32 = 50) throws -> SearchResults {
        let scope: SearchScope = preferencesStore.preferences.includeSnippetsInHistorySearch ? .clipsAndSnippets : .clipsOnly
        return try requireEngine().search(query: query, scope: scope, limit: limit)
    }

    public func searchSnippets(_ query: String, limit: UInt32 = 50) throws -> SearchResults {
        try requireEngine().search(query: query, scope: .snippetsOnly, limit: limit)
    }

    public func clipText(relativePath: String) throws -> String {
        try requireEngine().loadClipText(relativePath: relativePath)
    }

    public func clipFilePaths(relativePath: String) throws -> [String] {
        try requireEngine().loadClipFilePaths(relativePath: relativePath)
    }

    /// Loads an image clip as PNG bytes, served from the in-memory cache when possible.
    public func clipImage(relativePath: String) throws -> Data {
        if let cached = imageCache.data(for: relativePath) {
            return cached
        }
        let data = try requireEngine().loadClipImage(relativePath: relativePath)
        imageCache.store(data, for: relativePath)
        cachedImageCount = imageCache.count
        return data
    }

    /// Loads an image clip directly from the Sync Folder, bypassing the preview cache so a
    /// deleted or moved file fails instead of returning stale bytes.
    public func uncachedClipImage(relativePath: String) throws -> Data {
        try requireEngine().loadClipImage(relativePath: relativePath)
    }

    func engineForBackgroundRead() throws -> CoreEngine {
        try requireEngine()
    }

    func cachedClipImageData(relativePath: String) -> Data? {
        imageCache.data(for: relativePath)
    }

    func storeCachedClipImageData(_ data: Data, for relativePath: String, ifMatching engine: CoreEngine) {
        guard self.engine === engine else { return }
        imageCache.store(data, for: relativePath)
        cachedImageCount = imageCache.count
    }

    public func thumbnailPath(hash: String) throws -> String? {
        try requireEngine().thumbnailPath(hash: hash)
    }

    /// Thumbnail of a clip, cached in memory. `nil` for text clips or missing thumbnails.
    public func thumbnail(for summary: ClipSummary) -> NSImage? {
        guard let path = summary.thumbnailPath else { return nil }
        if let cached = thumbnailCache.object(forKey: path as NSString) {
            return cached
        }
        guard let image = NSImage(contentsOfFile: path) else { return nil }
        thumbnailCache.setObject(image, forKey: path as NSString)
        return image
    }

    /// Small 16x16 system icon for a `File Clip`, cached in a bounded `NSCache`.
    public func fileIcon(for summary: ClipSummary) -> NSImage? {
        guard summary.kind == .file, let path = summary.firstFilePath else { return nil }
        let fileManager = FileManager.default
        var isDirectory = ObjCBool(false)
        let exists = fileManager.fileExists(atPath: path, isDirectory: &isDirectory)
        let ext = (path as NSString).pathExtension.lowercased()
        let cacheKey: String
        if exists {
            cacheKey = isDirectory.boolValue ? "dir" : "path:\(path)"
        } else {
            cacheKey = ext.isEmpty ? "missing:file" : "missing:\(ext)"
        }
        if let cached = fileIconCache.object(forKey: cacheKey as NSString) {
            return cached
        }
        let icon: NSImage
        if exists {
            icon = NSWorkspace.shared.icon(forFile: path)
        } else if !ext.isEmpty, let type = UTType(filenameExtension: ext) {
            icon = NSWorkspace.shared.icon(for: type)
        } else {
            icon = NSWorkspace.shared.icon(for: .item)
        }
        icon.size = NSSize(width: 16, height: 16)
        fileIconCache.setObject(icon, forKey: cacheKey as NSString)
        return icon
    }

    public func config() throws -> ConfigSnapshot {
        try requireEngine().config()
    }

    /// Writes `config.toml` and re-reads the summaries, so the overview (visible history, Fold
    /// Groups) and stats reflect the new limits immediately.
    @discardableResult
    public func updateConfig(_ config: SyncConfig) throws -> ConfigSnapshot {
        let snapshot = try requireEngine().updateConfig(config: config)
        refresh()
        return snapshot
    }

    /// Forces a Reconcile (after the app returns from the background or a sync tool finishes).
    public func reconcile() throws {
        try requireEngine().reconcile()
    }

    /// Enqueues a non-blocking background Reconcile on the core's single-flight queue.
    /// No-op when the engine is closed.
    public func requestReconcile() {
        engine?.requestReconcile()
    }

    // MARK: - Snippets

    @discardableResult
    public func createSnippet(_ request: CreateSnippetRequest) throws -> Snippet {
        try requireEngine().createSnippet(request: request)
    }

    @discardableResult
    public func updateSnippet(relativePath: String, request: UpdateSnippetRequest) throws -> Snippet {
        try requireEngine().updateSnippet(relativePath: relativePath, request: request)
    }

    public func deleteSnippet(relativePath: String) throws {
        try requireEngine().deleteSnippet(relativePath: relativePath)
    }

    @discardableResult
    public func createSnippetGroup(_ request: CreateSnippetGroupRequest) throws -> SnippetGroup {
        try requireEngine().createSnippetGroup(request: request)
    }

    @discardableResult
    public func updateSnippetGroup(groupId: String, request: UpdateSnippetGroupRequest) throws -> SnippetGroup {
        try requireEngine().updateSnippetGroup(groupId: groupId, request: request)
    }

    public func deleteSnippetGroup(groupId: String) throws {
        try requireEngine().deleteSnippetGroup(groupId: groupId)
    }

    /// Dismisses a conflict notice after the user has handled it.
    public func clearSnippetConflicts() {
        snippetConflicts.removeAll()
    }

    // MARK: - External Import

    public func beginExternalImportSession() throws -> ExternalImportSession {
        try requireEngine().beginExternalImport()
    }

    @discardableResult
    public func importExternalBatch(_ request: ExternalImportRequest) throws -> ExternalImportReport {
        let report = try requireEngine().importExternalBatch(request: request)
        refresh()
        return report
    }

    // MARK: - Event handling

    private func handle(_ events: [CoreEvent]) {
        for event in events {
            switch event {
            case .historyChanged, .pinnedChanged:
                needsOverviewRefresh = true
            case .snippetsChanged:
                // Snippet counts live in `stats`, which is read with the overview.
                needsOverviewRefresh = true
                needsSnippetRefresh = true
            case .conflictDetected(let relativePath, let message):
                needsOverviewRefresh = true
                needsSnippetRefresh = true
                if !snippetConflicts.contains(where: { $0.relativePath == relativePath }) {
                    snippetConflicts.append(SnippetConflictNotice(relativePath: relativePath, message: message))
                }
            case .configWarning(let field, let message):
                let warning = ConfigWarning(field: field, message: message)
                if !configWarnings.contains(warning) {
                    configWarnings.append(warning)
                }
            case .syncAutoCopyCandidate(let relativePath, let createdAtMs, let kind):
                onSyncAutoCopyCandidate?(relativePath, createdAtMs, kind)
            }
        }
        if needsOverviewRefresh || needsSnippetRefresh {
            scheduleRefresh()
        }
    }

    private func scheduleRefresh() {
        guard pendingRefreshTask == nil else { return }
        pendingRefreshTask = Task { @MainActor [weak self] in
            guard let self else { return }
            self.pendingRefreshTask = nil
            self.refreshDirtyState()
        }
    }

    /// Re-reads every summary from the engine.
    public func refresh() {
        needsOverviewRefresh = true
        needsSnippetRefresh = true
        refreshDirtyState()
    }

    private func refreshDirtyState() {
        guard let engine else { return }
        if needsOverviewRefresh {
            needsOverviewRefresh = false
            do {
                overview = try engine.historyOverview()
                stats = try engine.stats()
            } catch {
                lastError = describe(error)
            }
        }
        if needsSnippetRefresh {
            needsSnippetRefresh = false
            do {
                snippetGroups = try engine.listSnippetGroups()
                let loadedSnippets = try engine.listSnippets()
                snippets = loadedSnippets
                enabledSnippetGroups = try engine.listEnabledSnippetGroups()
                enabledSnippetSummaries = try engine.listEnabledSnippetSummaries()
                snippetBodyByPath = Dictionary(
                    loadedSnippets.map { ($0.summary.relativePath, $0.body) },
                    uniquingKeysWith: { _, latest in latest }
                )
            } catch {
                lastError = describe(error)
            }
        }
    }

    // MARK: - Engine plumbing

    private func requireEngine() throws -> CoreEngine {
        guard let engine else {
            throw FoldclipStoreError.engineNotOpen
        }
        return engine
    }

    /// Drops the current engine (closing its SQLite handles), wipes the Local Cache and opens
    /// `syncFolderPath`. If that fails and `restoring` is given, the previous folder is
    /// re-opened so the app stays usable.
    private func reopen(syncFolderPath: String, restoring previous: String?) throws {
        engine?.close()
        engine = nil
        try wipeLocalCache()
        do {
            engine = try CoreEngine.open(syncFolder: syncFolderPath, cacheDir: cacheDirectory.path, listener: eventRelay)
        } catch {
            if let previous {
                engine = try? CoreEngine.open(syncFolder: previous, cacheDir: cacheDirectory.path, listener: eventRelay)
            }
            lastError = describe(error)
            refresh()
            throw error
        }
        lastError = nil
        refresh()
        migrateLegacyPromoteOnPasteIfNeeded()
    }

    /// One-time migration of the legacy device-local `promoteOnPaste` flag into the shared
    /// `history.move_to_top_on_paste`. Only an explicit `false` in an old preferences document
    /// is carried over; a missing or legacy `true` value keeps the existing shared config
    /// authoritative.
    private func migrateLegacyPromoteOnPasteIfNeeded() {
        guard preferencesStore.preferences.hasPendingPromoteOnPasteMigration,
              let engine
        else {
            return
        }
        do {
            var config = try engine.config().config
            if config.history.moveToTopOnPaste {
                config.history.moveToTopOnPaste = false
                _ = try engine.updateConfig(config: config)
            }
            preferencesStore.completePromoteOnPasteMigration()
            refresh()
        } catch {
            // Keep the pending marker so the next launch retries without blocking startup.
            lastError = describe(error)
        }
    }

    private func wipeLocalCache() throws {
        let fileManager = FileManager.default
        try fileManager.createDirectory(at: cacheDirectory, withIntermediateDirectories: true)
        for item in try fileManager.contentsOfDirectory(at: cacheDirectory, includingPropertiesForKeys: nil) {
            try fileManager.removeItem(at: item)
        }
    }

    /// Bytes used by every file under the Local Cache directory. Only the Local Cache (never the
    /// Sync Folder) is enumerated; a missing directory counts as empty.
    public func localCacheByteCount() -> Int64 {
        let fileManager = FileManager.default
        guard let enumerator = fileManager.enumerator(
            at: cacheDirectory,
            includingPropertiesForKeys: [.isRegularFileKey, .fileSizeKey],
            options: [.skipsHiddenFiles]
        ) else {
            return 0
        }
        var total: Int64 = 0
        for case let url as URL in enumerator {
            let values = try? url.resourceValues(forKeys: [.isRegularFileKey, .fileSizeKey])
            if values?.isRegularFile == true {
                total += Int64(values?.fileSize ?? 0)
            }
        }
        return total
    }

    /// URL of the open Sync Folder, or `nil` while the engine is closed.
    public var syncFolderURL: URL? {
        engine.map { URL(fileURLWithPath: $0.syncFolderPath(), isDirectory: true) }
    }

    /// Absolute URL of a snippet file identified by its Sync-Folder-relative path.
    public func snippetFileURL(relativePath: String) -> URL? {
        syncFolderURL?.appendingPathComponent(relativePath)
    }

    public func snippetBody(forRelativePath relativePath: String) -> String? {
        snippetBodyByPath[relativePath]
    }

    private func describe(_ error: Error) -> String {
        Self.userFacingErrorMessage(for: error)
    }

    /// Maps FFI, Cocoa, and Swift errors into user-facing Simplified Chinese messages instead of
    /// surfacing raw `String(reflecting: CoreError)` strings in Toast, preview, or settings UI.
    nonisolated public static func userFacingErrorMessage(for error: Error) -> String {
        if let coreError = error as? CoreError {
            return coreError.userFacingMessage
        }
        if let storeError = error as? FoldclipStoreError, let description = storeError.errorDescription {
            return description
        }
        if let cocoa = error as? CocoaError, cocoa.code == .fileNoSuchFile {
            return "找不到对应的文件或剪贴条目。"
        }
        if let localized = error as? LocalizedError, let description = localized.errorDescription {
            return description
        }
        return error.localizedDescription
    }
}

public extension CoreError {
    var userFacingMessage: String {
        switch self {
        case .Io(let message):
            "文件读写失败：\(message)"
        case .InvalidPath(let message):
            "无效路径：\(message)"
        case .InvalidConfig(let message):
            "配置无效：\(message)"
        case .PayloadTooLarge(let kind, _, let maxBytes):
            "内容超出体积上限（\(kind == .image ? "图片" : (kind == .file ? "文件" : "文本"))上限为 \(ByteCountFormatter.string(fromByteCount: Int64(clamping: maxBytes), countStyle: .file))）。"
        case .InvalidImage:
            "无法解码该图片。"
        case .InvalidTimestamp(let valueMs):
            "时间戳无效（\(valueMs)）。"
        case .NotFound(let message):
            "未找到目标项目：\(message)"
        case .AlreadyExists(let message):
            "目标项目已存在：\(message)"
        case .InvalidInput(let message):
            "输入无效：\(message)"
        case .InvalidUtf8(let path, _):
            "文件「\(path)」不是有效的 UTF-8 文本。"
        case .WriteVerificationFailed(let path, _, _):
            "写入校验失败：\(path)"
        case .LocalCache(let message):
            "本机缓存读写失败：\(message)"
        case .Serialization(let message):
            "数据格式解析失败：\(message)"
        }
    }
}

/// Observes `NSWorkspace.didWakeNotification` and triggers an asynchronous background Reconcile
/// without blocking the main thread.
@MainActor
public final class SystemWakeReconcileObserver {
    private let notificationCenter: NotificationCenter
    private let onWake: @MainActor () -> Void
    private var observer: NSObjectProtocol?

    public init(
        notificationCenter: NotificationCenter = NSWorkspace.shared.notificationCenter,
        onWake: @escaping @MainActor () -> Void
    ) {
        self.notificationCenter = notificationCenter
        self.onWake = onWake
    }

    deinit {
        if let observer {
            notificationCenter.removeObserver(observer)
        }
    }

    public func start() {
        guard observer == nil else { return }
        observer = notificationCenter.addObserver(
            forName: NSWorkspace.didWakeNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.onWake()
            }
        }
    }

    public func stop() {
        guard let observer else { return }
        notificationCenter.removeObserver(observer)
        self.observer = nil
    }
}

/// Observes the application's own active/inactive lifecycle notifications (never workspace-wide
/// activation for other apps) to pause and resume the inactivity memory trim timer.
@MainActor
public final class ApplicationActivityObserver {
    private let notificationCenter: NotificationCenter
    private let onBecomeActive: @MainActor () -> Void
    private let onBecomeInactive: @MainActor () -> Void
    private var observers: [NSObjectProtocol] = []

    public init(
        notificationCenter: NotificationCenter = .default,
        onBecomeActive: @escaping @MainActor () -> Void,
        onBecomeInactive: @escaping @MainActor () -> Void
    ) {
        self.notificationCenter = notificationCenter
        self.onBecomeActive = onBecomeActive
        self.onBecomeInactive = onBecomeInactive
    }

    deinit {
        for observer in observers {
            notificationCenter.removeObserver(observer)
        }
    }

    public func start() {
        guard observers.isEmpty else { return }
        let activeObserver = notificationCenter.addObserver(
            forName: NSApplication.didBecomeActiveNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.onBecomeActive()
            }
        }
        let inactiveObserver = notificationCenter.addObserver(
            forName: NSApplication.didResignActiveNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.onBecomeInactive()
            }
        }
        observers = [activeObserver, inactiveObserver]
    }

    public func stop() {
        for observer in observers {
            notificationCenter.removeObserver(observer)
        }
        observers.removeAll()
    }
}

/// Runs service bootstrap during application launch and routes fatal initialization errors
/// through a visible error handler rather than swallowing them silently.
@MainActor
public enum StartupBootstrap {
    public static func run<Services>(
        makeServices: @MainActor () throws -> Services,
        onFailure: @MainActor (Error) -> Void = presentFatalStartupErrorAndTerminate
    ) -> Services? {
        do {
            return try makeServices()
        } catch {
            onFailure(error)
            return nil
        }
    }

    public static func presentFatalStartupErrorAndTerminate(_ error: Error) {
        let alert = NSAlert()
        alert.alertStyle = .critical
        alert.messageText = "无法启动 Foldclip"
        alert.informativeText = FoldclipStore.userFacingErrorMessage(for: error)
        alert.addButton(withTitle: "退出")
        NSApplication.shared.activate(ignoringOtherApps: true)
        alert.runModal()
        NSApplication.shared.terminate(nil)
    }
}
