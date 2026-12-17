import Foundation

enum PerfScratchDirectory {
    static func makePerformanceScratchDirectory() throws -> URL {
        let url = FileManager.default.temporaryDirectory
            .appendingPathComponent("foldclip-perf-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        return url
    }

    static func removePerformanceScratchItem(at url: URL) {
        try? FileManager.default.removeItem(at: url)
    }
}
