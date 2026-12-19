import Foundation
import Testing
import FoldclipCoreBridge

/// Test pasteboard that both snapshots and writes, keeping the internal marker and change count
/// in sync like `NSPasteboard.general`.
private final class SelfSnapshotWritingClipboard: PasteboardWriting, PasteboardSnapshotProviding {
    var changeCount = 10
    private(set) var snapshot: StubPasteboardSnapshot?

    func currentSnapshot() -> PasteboardSnapshot? {
        snapshot
    }

    @discardableResult
    func write(text: String, markingInternal: Bool) -> Int {
        changeCount += 1
        var types = [PasteboardTypeIdentifier.plainText]
        if markingInternal {
            types.insert(PasteboardTypeIdentifier.internalMarker, at: 0)
        }
        snapshot = StubPasteboardSnapshot(
            changeCount: changeCount,
            typeIdentifiers: types,
            strings: [PasteboardTypeIdentifier.plainText: text]
        )
        return changeCount
    }

    @discardableResult
    func write(pngData: Data, markingInternal: Bool) -> Int {
        changeCount += 1
        var types = [PasteboardTypeIdentifier.png]
        if markingInternal {
            types.insert(PasteboardTypeIdentifier.internalMarker, at: 0)
        }
        snapshot = StubPasteboardSnapshot(
            changeCount: changeCount,
            typeIdentifiers: types,
            payloads: [PasteboardTypeIdentifier.png: pngData]
        )
        return changeCount
    }

    @discardableResult
    func write(fileURLs: [URL], fallbackPlainText: String, markingInternal: Bool) -> Int {
        changeCount += 1
        return changeCount
    }
}

@MainActor
@Suite("SyncAutoCopyService")
struct SyncAutoCopyServiceTests {
    private func makeService(
        enabled: Bool = true,
        clipboard: RecordingClipboardWriter = RecordingClipboardWriter(),
        observedAt: Date? = nil,
        loadText: @escaping @MainActor (String) throws -> String = { _ in "synced text" },
        loadImage: @escaping @MainActor (String) throws -> Data = { _ in TestFixtures.pngData() }
    ) -> (SyncAutoCopyService, RecordingClipboardWriter, SelfWriteRegistry) {
        var prefs = LocalPreferences()
        prefs.syncAutoCopyEnabled = enabled
        let selfWrites = SelfWriteRegistry()
        let service = SyncAutoCopyService(
            preferences: { prefs },
            clipboard: clipboard,
            selfWrites: selfWrites,
            loadText: loadText,
            loadImage: loadImage,
            lastNonSelfChangeObservedAt: { observedAt }
        )
        return (service, clipboard, selfWrites)
    }

    @Test("Text candidate writes the pasteboard as an internal write and registers its change count")
    func textCandidateWrites() {
        var loadedPath: String?
        let (service, clipboard, selfWrites) = makeService(loadText: { path in
            loadedPath = path
            return "hello from another device"
        })

        let written = service.handleCandidate(
            relativePath: "history/2026-12-19/000000001_abc.txt",
            createdAtMs: 1000,
            kind: .text
        )

        #expect(written)
        #expect(loadedPath == "history/2026-12-19/000000001_abc.txt")
        #expect(clipboard.texts == ["hello from another device"])
        #expect(clipboard.images.isEmpty)
        #expect(clipboard.markingFlags == [true])
        #expect(selfWrites.isRegistered(100))
    }

    @Test("Image candidate writes the loaded PNG data as an internal write")
    func imageCandidateWrites() {
        let png = TestFixtures.pngData()
        var loadedPath: String?
        let (service, clipboard, selfWrites) = makeService(loadImage: { path in
            loadedPath = path
            return png
        })

        let written = service.handleCandidate(
            relativePath: "history/2026-12-19/000000002_def.png",
            createdAtMs: 1000,
            kind: .image
        )

        #expect(written)
        #expect(loadedPath == "history/2026-12-19/000000002_def.png")
        #expect(clipboard.images == [png])
        #expect(clipboard.texts.isEmpty)
        #expect(clipboard.markingFlags == [true])
        #expect(selfWrites.isRegistered(100))
    }

    @Test("Disabled preference skips loading and leaves the pasteboard untouched")
    func disabledPreferenceSkips() {
        var textLoads = 0
        var imageLoads = 0
        let (service, clipboard, selfWrites) = makeService(
            enabled: false,
            loadText: { _ in textLoads += 1; return "text" },
            loadImage: { _ in imageLoads += 1; return TestFixtures.pngData() }
        )

        #expect(!service.handleCandidate(relativePath: "history/a.txt", createdAtMs: 1000, kind: .text))
        #expect(!service.handleCandidate(relativePath: "history/a.png", createdAtMs: 1000, kind: .image))

        #expect(textLoads == 0)
        #expect(imageLoads == 0)
        #expect(clipboard.texts.isEmpty)
        #expect(clipboard.images.isEmpty)
        #expect(clipboard.markingFlags.isEmpty)
        #expect(!selfWrites.isRegistered(100))
    }

    @Test("File clips and missing payloads are skipped without writing or registering")
    func fileAndMissingPayloadsSkip() {
        var imageLoads = 0
        let (service, clipboard, selfWrites) = makeService(
            loadText: { _ in throw CocoaError(.fileNoSuchFile) },
            loadImage: { _ in imageLoads += 1; throw CocoaError(.fileNoSuchFile) }
        )

        #expect(!service.handleCandidate(relativePath: "history/a.txt", createdAtMs: 1000, kind: .text))
        #expect(!service.handleCandidate(relativePath: "history/a.png", createdAtMs: 1000, kind: .image))

        imageLoads = 0
        #expect(!service.handleCandidate(relativePath: "a.pdf", createdAtMs: 1000, kind: .file))
        #expect(imageLoads == 0)
        #expect(clipboard.texts.isEmpty)
        #expect(clipboard.images.isEmpty)
        #expect(clipboard.markingFlags.isEmpty)
        #expect(!selfWrites.isRegistered(100))
    }

    @Test("Toggling the preference takes effect on the next candidate without replay")
    func preferenceChangeTakesEffectImmediately() {
        let suite = TestFixtures.makeUserDefaults()
        let preferences = LocalPreferencesStore(defaults: suite.defaults)
        let clipboard = RecordingClipboardWriter()
        let service = SyncAutoCopyService(
            preferences: { preferences.preferences },
            clipboard: clipboard,
            selfWrites: SelfWriteRegistry(),
            loadText: { _ in "synced text" },
            loadImage: { _ in TestFixtures.pngData() },
            lastNonSelfChangeObservedAt: { nil }
        )

        preferences.setSyncAutoCopyEnabled(false)
        #expect(!service.handleCandidate(relativePath: "history/a.txt", createdAtMs: 1000, kind: .text))
        #expect(clipboard.texts.isEmpty)

        preferences.setSyncAutoCopyEnabled(true)
        #expect(service.handleCandidate(relativePath: "history/b.txt", createdAtMs: 2000, kind: .text))
        #expect(clipboard.texts == ["synced text"])
    }

    @Test("A successful write notifies sequential paste with its change count; skipped candidates do not")
    func writeNotifiesSequentialPasteReset() {
        var writtenCounts: [Int] = []
        let (service, clipboard, _) = makeService()
        service.onClipboardWritten = { writtenCounts.append($0) }

        #expect(service.handleCandidate(relativePath: "history/a.txt", createdAtMs: 1000, kind: .text))
        #expect(writtenCounts == [100])
        #expect(clipboard.texts == ["synced text"])

        #expect(service.handleCandidate(relativePath: "history/a.png", createdAtMs: 1000, kind: .image))
        #expect(writtenCounts == [100, 101])

        #expect(!service.handleCandidate(relativePath: "history/a.pdf", createdAtMs: 1000, kind: .file))
        #expect(writtenCounts == [100, 101])
    }

    @Test("A written candidate is not recaptured by PasteboardMonitor")
    func writeIsNotRecapturedByMonitor() {
        let pasteboard = SelfSnapshotWritingClipboard()
        let selfWrites = SelfWriteRegistry()
        var prefs = LocalPreferences()
        prefs.syncAutoCopyEnabled = true
        let service = SyncAutoCopyService(
            preferences: { prefs },
            clipboard: pasteboard,
            selfWrites: selfWrites,
            loadText: { _ in "synced text" },
            loadImage: { _ in TestFixtures.pngData() },
            lastNonSelfChangeObservedAt: { nil }
        )
        let monitor = PasteboardMonitor(
            snapshotProvider: pasteboard,
            applicationProvider: StubApplicationProvider(),
            filter: PasteboardFilter(selfWrites: selfWrites),
            preferences: { prefs },
            deviceName: { "Test Mac" },
            onCapture: { _ in Issue.record("Sync auto-copy was recaptured") }
        )

        #expect(service.handleCandidate(relativePath: "history/a.txt", createdAtMs: 1000, kind: .text))
        #expect(pasteboard.changeCount == 11)
        #expect(monitor.pollOnce() == .ignored(.internalWrite))
        #expect(monitor.lastProcessedChangeCount == 11)
        #expect(monitor.lastNonSelfChangeObservedAt == nil)
    }

    @Test("A local pasteboard change observed strictly later wins over the synced clip")
    func laterLocalChangeBlocksTextAndImage() {
        let (service, clipboard, selfWrites) = makeService(observedAt: Date(timeIntervalSince1970: 1.001))

        #expect(!service.handleCandidate(relativePath: "history/a.txt", createdAtMs: 1000, kind: .text))
        #expect(!service.handleCandidate(relativePath: "history/a.png", createdAtMs: 1000, kind: .image))

        #expect(clipboard.texts.isEmpty)
        #expect(clipboard.images.isEmpty)
        #expect(!selfWrites.isRegistered(100))
    }

    @Test("A local change observed at the same timestamp or earlier does not block")
    func sameOrEarlierLocalChangeAllows() {
        let (service, clipboard, _) = makeService(observedAt: Date(timeIntervalSince1970: 1.0))

        #expect(service.handleCandidate(relativePath: "history/a.txt", createdAtMs: 1000, kind: .text))
        #expect(clipboard.texts == ["synced text"])

        let (earlierService, earlierClipboard, _) = makeService(observedAt: Date(timeIntervalSince1970: 0.5))
        #expect(earlierService.handleCandidate(relativePath: "history/a.txt", createdAtMs: 1000, kind: .text))
        #expect(earlierClipboard.texts == ["synced text"])
    }
}
