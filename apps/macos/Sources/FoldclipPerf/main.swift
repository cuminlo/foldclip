import Foundation
import FoldclipPerformanceSupport

@MainActor
func emitReport() throws {
    let environment = ProcessInfo.processInfo.environment
    let scenario = environment["FOLDCLIP_PERF_SCENARIO"] ?? "all"
    let idleSeconds = PerfConfig.idleSeconds(environment: environment)
    let report = try PerfRunner.run(scenario: scenario, idleSeconds: idleSeconds)
    let encoder = JSONEncoder()
    encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
    let data = try encoder.encode(report)
    if let outputPath = environment["FOLDCLIP_PERF_OUTPUT"] {
        try data.write(to: URL(fileURLWithPath: outputPath), options: .atomic)
    }
    print(String(decoding: data, as: UTF8.self))
}

do {
    try MainActor.assumeIsolated {
        try emitReport()
    }
} catch {
    fputs("FoldclipPerf error: \(error)\n", stderr)
    exit(1)
}
