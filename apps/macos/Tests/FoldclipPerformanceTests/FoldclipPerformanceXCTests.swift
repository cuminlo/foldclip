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

    private func measureLatency(
        prepare: @MainActor (PerformanceFixture) -> Void = { _ in },
        _ operation: @escaping @MainActor (PerformanceFixture) throws -> Void
    ) throws {
        try requirePerformanceTestsEnabled()
        try MainActor.assumeIsolated {
            let fixture = try PerformanceFixture()
            defer { fixture.cleanUp() }
            fixture.warmUpPanel()
            prepare(fixture)
            measure(metrics: [XCTClockMetric()], options: measureOptions(iterations: PerfConfig.timingIterations)) {
                MainActor.assumeIsolated {
                    do {
                        try operation(fixture)
                    } catch {
                        XCTFail("Performance scenario failed: \(error)")
                    }
                }
            }
        }
    }

    func testPanelOpenLatency() throws {
        try measureLatency { fixture in
            fixture.preparePanelOpen()
            fixture.panelOpenIteration()
        }
    }

    func testSearchLatency() throws {
        try measureLatency(prepare: { fixture in
            fixture.resetSearch()
        }, { fixture in
            fixture.searchIteration()
        })
    }

    func testCaptureLatency() throws {
        try measureLatency { fixture in
            try fixture.captureIteration()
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
