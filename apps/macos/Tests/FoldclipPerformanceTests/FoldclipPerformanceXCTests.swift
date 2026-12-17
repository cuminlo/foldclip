#if canImport(XCTest)
import Foundation
import XCTest
import FoldclipCoreBridge
import FoldclipPerformanceSupport

final class FoldclipPerformanceTests: XCTestCase {
    private func measureOptions(iterations: Int) -> XCTMeasureOptions {
        let options = XCTMeasureOptions()
        options.iterationCount = iterations
        return options
    }

    private func requirePerformanceTestsEnabled() throws {
        try XCTSkipUnless(
            ProcessInfo.processInfo.environment["FOLDCLIP_PERF_RUN_XCTEST"] == "1",
            "Set FOLDCLIP_PERF_RUN_XCTEST=1 to run performance measurements"
        )
    }

    func testEmitPerformanceReport() throws {
        let environment = ProcessInfo.processInfo.environment
        guard let outputPath = environment["FOLDCLIP_PERF_OUTPUT"] else { return }
        let scenario = environment["FOLDCLIP_PERF_SCENARIO"] ?? "all"
        let idleSeconds = PerfConfig.idleSeconds(environment: environment)
        let report = try MainActor.assumeIsolated {
            try PerfRunner.run(scenario: scenario, idleSeconds: idleSeconds)
        }
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        let data = try encoder.encode(report)
        try data.write(to: URL(fileURLWithPath: outputPath), options: .atomic)
        print(String(decoding: data, as: UTF8.self))
    }

    func testPanelOpenLatency() throws {
        try requirePerformanceTestsEnabled()
        try MainActor.assumeIsolated {
            let fixture = try PerformanceFixture()
            defer { fixture.cleanUp() }
            fixture.warmUpPanel()
            measure(metrics: [XCTClockMetric()], options: measureOptions(iterations: PerfConfig.timingIterations)) {
                MainActor.assumeIsolated {
                    fixture.panelOpenIteration()
                }
            }
        }
    }

    func testSearchLatency() throws {
        try requirePerformanceTestsEnabled()
        try MainActor.assumeIsolated {
            let fixture = try PerformanceFixture()
            defer { fixture.cleanUp() }
            fixture.warmUpPanel()
            fixture.resetSearch()
            measure(metrics: [XCTClockMetric()], options: measureOptions(iterations: PerfConfig.timingIterations)) {
                MainActor.assumeIsolated {
                    fixture.searchIteration()
                }
            }
        }
    }

    func testCaptureLatency() throws {
        try requirePerformanceTestsEnabled()
        try MainActor.assumeIsolated {
            let fixture = try PerformanceFixture()
            defer { fixture.cleanUp() }
            fixture.warmUpPanel()
            measure(metrics: [XCTClockMetric()], options: measureOptions(iterations: PerfConfig.timingIterations)) {
                MainActor.assumeIsolated {
                    do {
                        try fixture.captureIteration()
                    } catch {
                        XCTFail("Capture scenario failed: \(error)")
                    }
                }
            }
        }
    }

    func testColdStartRSS() throws {
        try requirePerformanceTestsEnabled()
        let setup = try MainActor.assumeIsolated { try ColdStartSetup() }
        defer { MainActor.assumeIsolated { setup.cleanUp() } }
        measure(metrics: [XCTMemoryMetric()], options: measureOptions(iterations: 3)) {
            MainActor.assumeIsolated {
                do {
                    let store = try setup.openColdStore()
                    let rss = currentResidentMemoryBytes()
                    print("FoldclipPerformance coldStartRSSBytes=\(rss)")
                    store.shutdown()
                } catch {
                    XCTFail("Cold start scenario failed: \(error)")
                }
            }
        }
    }

    func testIdleRSS() throws {
        try requirePerformanceTestsEnabled()
        let idleSeconds = PerfConfig.idleSeconds()
        let setup = try MainActor.assumeIsolated { try ColdStartSetup() }
        defer { MainActor.assumeIsolated { setup.cleanUp() } }
        measure(metrics: [XCTMemoryMetric()], options: measureOptions(iterations: 1)) {
            MainActor.assumeIsolated {
                do {
                    let store = try setup.openColdStore()
                    let before = currentResidentMemoryBytes()
                    Thread.sleep(forTimeInterval: idleSeconds)
                    let after = currentResidentMemoryBytes()
                    print(
                        "FoldclipPerformance idleRSSBytes=\(after) coldStartRSSBytes=\(before) idleWindowSeconds=\(idleSeconds)"
                    )
                    store.shutdown()
                } catch {
                    XCTFail("Idle scenario failed: \(error)")
                }
            }
        }
    }
}
#endif
