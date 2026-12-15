import Foundation
import XCTest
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

final class FoldclipCoreBridgeTests: XCTestCase {
    func testCoreVersionAndConfigSchema() {
        XCTAssertFalse(coreVersion().isEmpty)
        XCTAssertEqual(coreVersion(), FoldclipBridgeInfo.coreVersionString)
        XCTAssertGreaterThanOrEqual(coreConfigSchema(), 1)
        XCTAssertEqual(coreConfigSchema(), FoldclipBridgeInfo.configSchemaVersion)
    }

    func testResolveSyncFolderPathExplicit() throws {
        let resolved = try resolveSyncFolderPath(explicit: "/tmp/foldclip-explicit")
        XCTAssertEqual(resolved, "/tmp/foldclip-explicit")
    }

    func testOpenEngineWriteAndReadHistoryClip() throws {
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
            XCTFail("Unexpected SkippedPinned at \(existingRelativePath)")
            return
        }

        XCTAssertFalse(written.relativePath.isEmpty)
        XCTAssertFalse(written.hash.isEmpty)

        let overview = try engine.historyOverview()
        XCTAssertEqual(overview.totalHistoryCount, 1)
        XCTAssertEqual(overview.visibleHistory.count, 1)
        XCTAssertTrue(overview.visibleHistory[0].previewText.contains(payload))

        let loadedText = try engine.loadClipText(relativePath: written.relativePath)
        XCTAssertEqual(loadedText, payload)
        XCTAssertFalse(listener.recordedEvents().isEmpty)
    }
}
