import Foundation

public struct PartialPerformanceMetrics: Codable {
    public var panelOpenMs: Double?
    public var searchMs: Double?
    public var captureMs: Double?
    public var coldStartRSSBytes: UInt64?
    public var idleRSSBytes: UInt64?
}

public struct PartialPerformanceReport: Codable {
    public var scenario: String
    public var idleWindowSeconds: Double
    public var metrics: PartialPerformanceMetrics
}

@MainActor
public enum PerfRunner {
    public static func run(scenario: String, idleSeconds: Double) throws -> PartialPerformanceReport {
        switch scenario {
        case "ui":
            return try runUI(scenario: scenario, idleSeconds: idleSeconds)
        case "coldStart":
            let bytes = try measureColdStartRSS()
            return PartialPerformanceReport(
                scenario: scenario,
                idleWindowSeconds: idleSeconds,
                metrics: PartialPerformanceMetrics(coldStartRSSBytes: bytes)
            )
        case "idle":
            let sample = try measureIdleRSS(idleSeconds: idleSeconds)
            return PartialPerformanceReport(
                scenario: scenario,
                idleWindowSeconds: idleSeconds,
                metrics: PartialPerformanceMetrics(idleRSSBytes: sample.idleRSSBytes)
            )
        case "all":
            // Measure RSS before the AppKit panel fixture so UI allocations do not
            // inflate the cold-start and idle memory readings.
            let sample = try measureIdleRSS(idleSeconds: idleSeconds)
            var report = try runUI(scenario: scenario, idleSeconds: idleSeconds)
            report.metrics.coldStartRSSBytes = sample.coldStartRSSBytes
            report.metrics.idleRSSBytes = sample.idleRSSBytes
            return report
        default:
            throw PerfError.invalidScenario(scenario)
        }
    }

    private static func runUI(scenario: String, idleSeconds: Double) throws -> PartialPerformanceReport {
        let fixture = try PerformanceFixture()
        defer { fixture.cleanUp() }
        fixture.warmUpPanel()
        let panelOpenMs = PerfClock.medianMilliseconds { fixture.panelOpenIteration() }
        fixture.resetSearch()
        let searchMs = PerfClock.medianMilliseconds { fixture.searchIteration() }
        let captureMs = try PerfClock.medianMilliseconds { try fixture.captureIteration() }
        return PartialPerformanceReport(
            scenario: scenario,
            idleWindowSeconds: idleSeconds,
            metrics: PartialPerformanceMetrics(
                panelOpenMs: panelOpenMs,
                searchMs: searchMs,
                captureMs: captureMs
            )
        )
    }

    private static func measureColdStartRSS() throws -> UInt64 {
        let setup = try ColdStartSetup()
        defer { setup.cleanUp() }
        let store = try setup.openColdStore()
        defer { store.shutdown() }
        return currentResidentMemoryBytes()
    }

    private static func measureIdleRSS(
        idleSeconds: Double
    ) throws -> (coldStartRSSBytes: UInt64, idleRSSBytes: UInt64) {
        let setup = try ColdStartSetup()
        defer { setup.cleanUp() }
        let store = try setup.openColdStore()
        defer { store.shutdown() }
        let coldStartRSSBytes = currentResidentMemoryBytes()
        Thread.sleep(forTimeInterval: idleSeconds)
        let idleRSSBytes = currentResidentMemoryBytes()
        return (coldStartRSSBytes, idleRSSBytes)
    }
}
