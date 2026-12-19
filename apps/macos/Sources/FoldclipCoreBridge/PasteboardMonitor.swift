import AppKit
import Foundation
import Observation

/// Supplies the current pasteboard state, or `nil` when it cannot be read.
public protocol PasteboardSnapshotProviding: AnyObject {
    func currentSnapshot() -> PasteboardSnapshot?
}

/// Reports the application that currently owns keyboard focus.
public protocol FrontmostApplicationProviding: AnyObject {
    var frontmostApplication: SourceApplication? { get }
    var frontmostRunningApplication: NSRunningApplication? { get }
}

public extension FrontmostApplicationProviding {
    var frontmostRunningApplication: NSRunningApplication? { nil }
}

/// Writes Foldclip's own content to the pasteboard and returns the resulting `changeCount`.
public protocol PasteboardWriting: AnyObject {
    @discardableResult
    func write(text: String, markingInternal: Bool) -> Int
    @discardableResult
    func write(pngData: Data, markingInternal: Bool) -> Int
    @discardableResult
    func write(fileURLs: [URL], fallbackPlainText: String, markingInternal: Bool) -> Int
}

public extension PasteboardWriting {
    @discardableResult
    func write(fileURLs: [URL], fallbackPlainText: String, markingInternal: Bool) -> Int {
        write(text: fallbackPlainText, markingInternal: markingInternal)
    }
}

/// Production adapter over `NSPasteboard.general`.
public final class SystemPasteboard: PasteboardSnapshotProviding, PasteboardWriting {
    private let pasteboard: NSPasteboard

    public init(pasteboard: NSPasteboard = .general) {
        self.pasteboard = pasteboard
    }

    public func currentSnapshot() -> PasteboardSnapshot? {
        SystemPasteboardSnapshot(pasteboard: pasteboard)
    }

    public func write(text: String, markingInternal: Bool) -> Int {
        pasteboard.clearContents()
        if markingInternal {
            pasteboard.setData(Self.markerData, forType: Self.internalType)
        }
        pasteboard.setString(text, forType: .string)
        return pasteboard.changeCount
    }

    public func write(pngData: Data, markingInternal: Bool) -> Int {
        pasteboard.clearContents()
        if markingInternal {
            pasteboard.setData(Self.markerData, forType: Self.internalType)
        }
        pasteboard.setData(pngData, forType: .png)
        return pasteboard.changeCount
    }

    public func write(fileURLs: [URL], fallbackPlainText: String, markingInternal: Bool) -> Int {
        pasteboard.clearContents()
        var items: [NSPasteboardItem] = []
        for (index, url) in fileURLs.enumerated() {
            let item = NSPasteboardItem()
            item.setString(url.absoluteString, forType: .fileURL)
            if index == 0 {
                if markingInternal {
                    item.setData(Self.markerData, forType: Self.internalType)
                }
                if !fallbackPlainText.isEmpty {
                    item.setString(fallbackPlainText, forType: .string)
                }
            }
            items.append(item)
        }
        if items.isEmpty {
            if markingInternal {
                pasteboard.setData(Self.markerData, forType: Self.internalType)
            }
            pasteboard.setString(fallbackPlainText, forType: .string)
        } else {
            pasteboard.writeObjects(items)
        }
        return pasteboard.changeCount
    }

    private static let internalType = NSPasteboard.PasteboardType(rawValue: PasteboardTypeIdentifier.internalMarker)
    /// Payload stored under the internal marker type.
    private static let markerData = Data("foldclip".utf8)
}

/// Production provider backed by `NSWorkspace`.
public final class WorkspaceFrontmostApplicationProvider: FrontmostApplicationProviding {
    public init() {}

    public var frontmostRunningApplication: NSRunningApplication? {
        NSWorkspace.shared.frontmostApplication
    }

    public var frontmostApplication: SourceApplication? {
        guard let application = frontmostRunningApplication else {
            return nil
        }
        return SourceApplication(
            bundleIdentifier: application.bundleIdentifier,
            localizedName: application.localizedName
        )
    }
}

public enum PasteboardPollOutcome: Equatable {
    case unchanged
    case ignored(PasteboardIgnoreReason)
    case captured(PasteboardCapture)
}

/// Polls the pasteboard's `changeCount` every 250–300 ms and routes each new state through
/// `PasteboardFilter`. `pollOnce()` is synchronous so the whole pipeline is unit-testable
/// without a run loop or a real pasteboard.
@MainActor
@Observable
public final class PasteboardMonitor {
    public static let minimumPollingInterval: TimeInterval = 0.25
    public static let maximumPollingInterval: TimeInterval = 0.3
    /// Midpoint of the 250–300 ms window.
    public nonisolated static let defaultPollingInterval: TimeInterval = 0.275

    public static func clampPollingInterval(_ interval: TimeInterval) -> TimeInterval {
        min(max(interval, minimumPollingInterval), maximumPollingInterval)
    }

    @ObservationIgnored private let snapshotProvider: any PasteboardSnapshotProviding
    @ObservationIgnored private let applicationProvider: any FrontmostApplicationProviding
    @ObservationIgnored private let filter: PasteboardFilter
    @ObservationIgnored private let preferences: @MainActor () -> LocalPreferences
    @ObservationIgnored private let deviceName: () -> String?
    @ObservationIgnored private var cachedDeviceName: String??
    @ObservationIgnored private let pollingInterval: TimeInterval
    @ObservationIgnored private let now: () -> Date
    @ObservationIgnored private let onCapture: @MainActor (PasteboardCapture) -> Void
    @ObservationIgnored private var pollingTask: Task<Void, Never>?

    public private(set) var isRunning = false
    /// The last `changeCount` that was examined; `nil` until the first poll or `start()`.
    public private(set) var lastProcessedChangeCount: Int?
    /// When the monitor last observed a pasteboard change not written by Foldclip itself.
    /// Includes changes filtered out before ingestion (sensitive markers, blocked apps, …).
    public private(set) var lastNonSelfChangeObservedAt: Date?

    public init(
        snapshotProvider: any PasteboardSnapshotProviding,
        applicationProvider: any FrontmostApplicationProviding,
        filter: PasteboardFilter,
        preferences: @escaping @MainActor () -> LocalPreferences,
        deviceName: @escaping () -> String? = { Host.current().localizedName },
        pollingInterval: TimeInterval = PasteboardMonitor.defaultPollingInterval,
        now: @escaping () -> Date = { Date() },
        onCapture: @escaping @MainActor (PasteboardCapture) -> Void
    ) {
        self.snapshotProvider = snapshotProvider
        self.applicationProvider = applicationProvider
        self.filter = filter
        self.preferences = preferences
        self.deviceName = deviceName
        self.pollingInterval = Self.clampPollingInterval(pollingInterval)
        self.now = now
        self.onCapture = onCapture
    }

    /// Starts polling. Content already on the pasteboard before the first `start()` is not
    /// recorded; only changes that happen afterwards are.
    public func start() {
        guard !isRunning else { return }
        isRunning = true
        if lastProcessedChangeCount == nil {
            lastProcessedChangeCount = snapshotProvider.currentSnapshot()?.changeCount
        }
        pollingTask = Task { @MainActor [weak self] in
            while let self, !Task.isCancelled {
                self.pollOnce()
                try? await Task.sleep(for: .seconds(self.pollingInterval))
            }
        }
    }

    public func stop() {
        pollingTask?.cancel()
        pollingTask = nil
        isRunning = false
    }

    /// Examines the pasteboard once. Returns `.unchanged` when `changeCount` has not moved.
    @discardableResult
    public func pollOnce() -> PasteboardPollOutcome {
        guard let snapshot = snapshotProvider.currentSnapshot() else {
            return .unchanged
        }
        if let last = lastProcessedChangeCount, last == snapshot.changeCount {
            return .unchanged
        }
        lastProcessedChangeCount = snapshot.changeCount
        let context = PasteboardFilterContext(
            preferences: preferences(),
            sourceApplication: applicationProvider.frontmostApplication,
            deviceName: resolvedDeviceName()
        )
        switch filter.decide(snapshot, context: context) {
        case .ignored(let reason):
            switch reason {
            case .internalWrite, .registeredChangeCount:
                break
            default:
                lastNonSelfChangeObservedAt = now()
            }
            return .ignored(reason)
        case .captured(let capture):
            lastNonSelfChangeObservedAt = now()
            onCapture(capture)
            return .captured(capture)
        }
    }

    private func resolvedDeviceName() -> String? {
        if let cachedDeviceName {
            return cachedDeviceName
        }
        let resolved = deviceName()
        cachedDeviceName = resolved
        return resolved
    }
}
