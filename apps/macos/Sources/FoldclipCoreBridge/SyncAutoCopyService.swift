import Foundation

/// Writes newly synced History Clips to the macOS system pasteboard when the local
/// preference is enabled. Core decides which runtime external addition is the newest History
/// Clip and emits a candidate; this coordinator only loads its payload lazily, protects a newer
/// local clipboard change, writes the pasteboard with Foldclip's internal marker and registers
/// the resulting `changeCount` so `PasteboardMonitor` never recaptures it. It never promotes,
/// pins, sends ⌘V, or shows UI.
@MainActor
public final class SyncAutoCopyService {
    public typealias TextLoader = @MainActor (String) throws -> String
    public typealias ImageLoader = @MainActor (String) throws -> Data

    private let preferences: @MainActor () -> LocalPreferences
    private let clipboard: any PasteboardWriting
    private let selfWrites: SelfWriteRegistry
    private let loadText: TextLoader
    private let loadImage: ImageLoader
    private let lastNonSelfChangeObservedAt: @MainActor () -> Date?
    /// Called after a successful pasteboard write so sequential paste can drop its frozen
    /// session and restart from the newest history on the next trigger.
    public var onClipboardWritten: (@MainActor (Int) -> Void)?

    public init(
        preferences: @escaping @MainActor () -> LocalPreferences,
        clipboard: any PasteboardWriting,
        selfWrites: SelfWriteRegistry,
        loadText: @escaping TextLoader,
        loadImage: @escaping ImageLoader,
        lastNonSelfChangeObservedAt: @escaping @MainActor () -> Date?
    ) {
        self.preferences = preferences
        self.clipboard = clipboard
        self.selfWrites = selfWrites
        self.loadText = loadText
        self.loadImage = loadImage
        self.lastNonSelfChangeObservedAt = lastNonSelfChangeObservedAt
    }

    /// Handles one `SyncAutoCopyCandidate` event. Returns `true` when the clip was written to
    /// the pasteboard; missing payloads and disabled/protected states silently return `false`.
    @discardableResult
    public func handleCandidate(
        relativePath: String,
        createdAtMs: Int64,
        kind: ClipKind
    ) -> Bool {
        guard preferences().syncAutoCopyEnabled else {
            return false
        }
        if let observedAt = lastNonSelfChangeObservedAt(),
           observedAt.timeIntervalSince1970 * 1000 > Double(createdAtMs)
        {
            return false
        }
        switch kind {
        case .text:
            guard let text = try? loadText(relativePath) else {
                return false
            }
            return finishWrite(changeCount: clipboard.write(text: text, markingInternal: true))
        case .image:
            guard let pngData = try? loadImage(relativePath) else {
                return false
            }
            return finishWrite(changeCount: clipboard.write(pngData: pngData, markingInternal: true))
        case .file:
            return false
        }
    }

    private func finishWrite(changeCount: Int) -> Bool {
        selfWrites.register(changeCount: changeCount)
        onClipboardWritten?(changeCount)
        return true
    }
}
