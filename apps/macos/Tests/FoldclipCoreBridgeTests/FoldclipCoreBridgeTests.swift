import Foundation
import Testing
import FoldclipCoreBridge

private final class RecordingEventListener: CoreEventListener, @unchecked Sendable {
    private let lock = NSLock()
    private var events: [CoreEvent] = []

    func onEvent(event: CoreEvent) throws {
        lock.lock()
        defer { lock.unlock() }
        events.append(event)
    }

    func recordedEvents() -> [CoreEvent] {
        lock.lock()
        defer { lock.unlock() }
        return events
    }
}

@Suite("FoldclipCoreBridge Integration")
struct FoldclipCoreBridgeTests {
    @Test("Exposes non-empty core version and config schema")
    func coreVersionAndConfigSchema() {
        #expect(!coreVersion().isEmpty)
        #expect(coreVersion() == FoldclipBridgeInfo.coreVersionString)
        #expect(coreConfigSchema() >= 1)
        #expect(coreConfigSchema() == FoldclipBridgeInfo.configSchemaVersion)
    }

    @Test("Explicit sync folder path wins")
    func resolveSyncFolderPathExplicit() throws {
        let resolved = try resolveSyncFolderPath(explicit: "/tmp/foldclip-explicit")
        #expect(resolved == "/tmp/foldclip-explicit")
    }

    @Test("Opens engine, writes a history clip, and reads it back")
    func openEngineWriteAndReadHistoryClip() throws {
        let tempRoot = FileManager.default.temporaryDirectory
            .appendingPathComponent("foldclip-swiftpm-test-\(UUID().uuidString)", isDirectory: true)
        let syncDir = tempRoot.appendingPathComponent("sync", isDirectory: true)
        let cacheDir = tempRoot.appendingPathComponent("cache", isDirectory: true)
        try FileManager.default.createDirectory(at: tempRoot, withIntermediateDirectories: true)
        defer {
            try? FileManager.default.removeItem(at: tempRoot)
        }

        let listener = RecordingEventListener()
        let engine = try CoreEngine.open(
            syncFolder: syncDir.path,
            cacheDir: cacheDir.path,
            listener: listener
        )
        defer {
            engine.close()
        }

        let payload = "Hello from Foldclip SwiftPM"
        let outcome = try engine.writeTextClip(
            text: payload,
            options: WriteClipOptions(createdAtMs: nil, sidecar: .disabled)
        )

        let written: WrittenClip
        switch outcome {
        case .written(let clip):
            written = clip
        case .skippedPinned(let existingRelativePath, _):
            Issue.record("Unexpected SkippedPinned at \(existingRelativePath)")
            return
        }

        #expect(!written.relativePath.isEmpty)
        #expect(!written.hash.isEmpty)

        let overview = try engine.historyOverview()
        #expect(overview.totalHistoryCount == 1)
        #expect(overview.visibleHistory.count == 1)
        #expect(overview.visibleHistory[0].previewText.contains(payload))

        let loadedText = try engine.loadClipText(relativePath: written.relativePath)
        #expect(loadedText == payload)
        #expect(!listener.recordedEvents().isEmpty)
    }
}
