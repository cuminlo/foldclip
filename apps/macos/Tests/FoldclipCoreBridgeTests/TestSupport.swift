import AppKit
import Foundation
import FoldclipCoreBridge

struct StubPasteboardSnapshot: PasteboardSnapshot {
    var changeCount: Int
    var typeIdentifiers: [String]
    var strings: [String: String] = [:]
    var payloads: [String: Data] = [:]
    var fileURLs: [String]? = nil

    func string(forTypeIdentifier identifier: String) -> String? {
        strings[identifier]
    }

    func data(forTypeIdentifier identifier: String) -> Data? {
        payloads[identifier]
    }

    func fileURLStrings() -> [String] {
        if let fileURLs {
            return fileURLs
        }
        guard typeIdentifiers.contains(PasteboardTypeIdentifier.fileURL),
              let single = strings[PasteboardTypeIdentifier.fileURL]
        else {
            return []
        }
        return [single]
    }

    static func text(_ text: String, changeCount: Int = 1) -> StubPasteboardSnapshot {
        StubPasteboardSnapshot(
            changeCount: changeCount,
            typeIdentifiers: [PasteboardTypeIdentifier.plainText],
            strings: [PasteboardTypeIdentifier.plainText: text]
        )
    }
}

final class StubSnapshotProvider: PasteboardSnapshotProviding {
    var snapshot: PasteboardSnapshot?

    init(_ snapshot: PasteboardSnapshot? = nil) {
        self.snapshot = snapshot
    }

    func currentSnapshot() -> PasteboardSnapshot? {
        snapshot
    }
}

final class StubApplicationProvider: FrontmostApplicationProviding {
    var frontmostApplication: SourceApplication?

    init(_ application: SourceApplication? = nil) {
        frontmostApplication = application
    }
}

final class RecordingClipboardWriter: PasteboardWriting {
    var texts: [String] = []
    var images: [Data] = []
    var fileURLBatches: [[URL]] = []
    var fileFallbackTexts: [String] = []
    var markingFlags: [Bool] = []
    var nextChangeCount = 100

    func write(text: String, markingInternal: Bool) -> Int {
        texts.append(text)
        markingFlags.append(markingInternal)
        defer { nextChangeCount += 1 }
        return nextChangeCount
    }

    func write(pngData: Data, markingInternal: Bool) -> Int {
        images.append(pngData)
        markingFlags.append(markingInternal)
        defer { nextChangeCount += 1 }
        return nextChangeCount
    }

    func write(fileURLs: [URL], fallbackPlainText: String, markingInternal: Bool) -> Int {
        fileURLBatches.append(fileURLs)
        fileFallbackTexts.append(fallbackPlainText)
        markingFlags.append(markingInternal)
        defer { nextChangeCount += 1 }
        return nextChangeCount
    }
}

final class FakeFocusRestorer: FrontmostApplicationRestoring {
    var remembered: SourceApplication?
    var restoreResult = true
    private(set) var restoreCount = 0

    func rememberFrontmostApplication(_ application: SourceApplication?) {
        remembered = application
    }

    func restoreFrontmostApplication() -> Bool {
        restoreCount += 1
        return restoreResult
    }
}

final class FakePasteDispatcher: PasteKeystrokeDispatching {
    private(set) var dispatchCount = 0
    var result = true

    func dispatchPasteShortcut() -> Bool {
        dispatchCount += 1
        return result
    }
}

enum TestFixtures {
    static func makeTemporaryDirectory() throws -> URL {
        let url = FileManager.default.temporaryDirectory
            .appendingPathComponent("foldclip-tests-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        return url
    }

    /// An isolated, initially empty defaults suite; call `removePersistentDomain` on return.
    static func makeUserDefaults() -> (defaults: UserDefaults, suiteName: String) {
        let suiteName = "com.foldclip.tests.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suiteName)!
        defaults.removePersistentDomain(forName: suiteName)
        return (defaults, suiteName)
    }

    static func pngData() -> Data {
        pixelRepresentation().representation(using: .png, properties: [:])!
    }

    static func tiffData() -> Data {
        pixelRepresentation().representation(using: .tiff, properties: [:])!
    }

    static func isPNG(_ data: Data) -> Bool {
        data.starts(with: [0x89, 0x50, 0x4E, 0x47])
    }

    private static func pixelRepresentation() -> NSBitmapImageRep {
        NSBitmapImageRep(
            bitmapDataPlanes: nil,
            pixelsWide: 2,
            pixelsHigh: 2,
            bitsPerSample: 8,
            samplesPerPixel: 4,
            hasAlpha: true,
            isPlanar: false,
            colorSpaceName: .deviceRGB,
            bytesPerRow: 0,
            bitsPerPixel: 0
        )!
    }

    /// Sync-Folder-relative paths of every file under `directory` (symlinks such as `/var` → `/private/var` resolved on both sides).
    static func relativeFiles(in directory: URL) throws -> Set<String> {
        let root = directory.resolvingSymlinksInPath().path
        let enumerator = FileManager.default.enumerator(at: URL(fileURLWithPath: root), includingPropertiesForKeys: nil)!
        var files = Set<String>()
        for case let url as URL in enumerator where url.hasDirectoryPath == false {
            files.insert(String(url.resolvingSymlinksInPath().path.dropFirst(root.count + 1)))
        }
        return files
    }

    // MARK: - FFI summaries (panel state tests)

    static func clip(
        _ rank: Int,
        zone: ClipZone = .history,
        kind: ClipKind = .text,
        preview: String? = nil,
        sourceAppName: String? = "Editor",
        imageWidth: UInt32? = nil,
        imageHeight: UInt32? = nil,
        fileCount: UInt32? = nil,
        firstFilePath: String? = nil
    ) -> ClipSummary {
        ClipSummary(
            id: "clip-\(rank)",
            zone: zone,
            kind: kind,
            hash: "hash-\(rank)",
            createdAtMs: Int64(10_000 - rank),
            previewText: preview ?? "clip \(rank)",
            byteSize: UInt64(rank + 1),
            relativePath: "2026/12/16/clip-\(rank).txt",
            sourceApp: "com.example.editor",
            sourceAppName: sourceAppName,
            device: "Mac",
            imageWidth: imageWidth,
            imageHeight: imageHeight,
            thumbnailPath: nil,
            fileCount: fileCount,
            firstFilePath: firstFilePath
        )
    }

    static func foldGroup(_ index: UInt32, startRank: UInt32, size: UInt32 = 10) -> FoldGroup {
        FoldGroup(index: index, startRank: startRank, endRank: startRank + size - 1, count: size)
    }

    static func overview(
        pinned: [ClipSummary] = [],
        visible: [ClipSummary],
        groups: [FoldGroup] = []
    ) -> HistoryOverview {
        let folded = groups.reduce(UInt32(0)) { $0 + $1.count }
        return HistoryOverview(
            pinned: pinned,
            visibleHistory: visible,
            foldGroups: groups,
            totalHistoryCount: UInt32(pinned.count + visible.count) + folded
        )
    }

    static func snippetGroup(_ id: String, name: String, count: UInt32 = 1) -> SnippetGroup {
        SnippetGroup(id: id, name: name, dirName: id, order: 0, enabled: true, snippetCount: count)
    }

    static func snippet(_ id: String, group: SnippetGroup, title: String, order: Int32 = 0) -> SnippetSummary {
        SnippetSummary(
            id: id,
            groupId: group.id,
            groupName: group.name,
            title: title,
            order: order,
            enabled: true,
            relativePath: "Snippets/\(group.dirName)/\(id).md",
            hasConflict: false
        )
    }
}
