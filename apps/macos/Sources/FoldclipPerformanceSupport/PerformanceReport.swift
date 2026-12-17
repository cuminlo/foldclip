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

private enum PerfScenario: String {
    case ui
    case coldStart
    case idle
    case all
}

@MainActor
public enum PerfRunner {
    public static func run(scenario: String, idleSeconds: Double) throws -> PartialPerformanceReport {
        guard let parsedScenario = PerfScenario(rawValue: scenario) else {
            throw PerfError.invalidScenario(scenario)
        }
        switch parsedScenario {
        case .ui:
            return try runUI(scenario: parsedScenario.rawValue, idleSeconds: idleSeconds)
        case .coldStart:
            let sample = try measureRSS(idleSeconds: 0)
            return PartialPerformanceReport(
                scenario: parsedScenario.rawValue,
                idleWindowSeconds: idleSeconds,
                metrics: PartialPerformanceMetrics(coldStartRSSBytes: sample.coldStartRSSBytes)
            )
        case .idle:
            let sample = try measureRSS(idleSeconds: idleSeconds)
            return PartialPerformanceReport(
                scenario: parsedScenario.rawValue,
                idleWindowSeconds: idleSeconds,
                metrics: PartialPerformanceMetrics(idleRSSBytes: sample.idleRSSBytes)
            )
        case .all:
            // Measure RSS before the AppKit panel fixture so UI allocations do not
            // inflate the cold-start and idle memory readings.
            let sample = try measureRSS(idleSeconds: idleSeconds)
            var report = try runUI(scenario: parsedScenario.rawValue, idleSeconds: idleSeconds)
            report.metrics.coldStartRSSBytes = sample.coldStartRSSBytes
            report.metrics.idleRSSBytes = sample.idleRSSBytes
            return report
        }
    }

    private static func runUI(scenario: String, idleSeconds: Double) throws -> PartialPerformanceReport {
        let fixture = try PerformanceFixture()
        defer { fixture.cleanUp() }
        fixture.warmUpPanel()
        let panelOpenMs = PerfClock.minimumMilliseconds(
            prepare: { fixture.preparePanelOpen() }
        ) {
            fixture.panelOpenIteration()
        }
        fixture.resetSearch()
        let searchMs = PerfClock.minimumMilliseconds { fixture.searchIteration() }
        let captureMs = try PerfClock.minimumMilliseconds { try fixture.captureIteration() }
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

    private static func measureRSS(
        idleSeconds: Double
    ) throws -> (coldStartRSSBytes: UInt64, idleRSSBytes: UInt64) {
        let setup = try ColdStartSetup()
        defer { setup.cleanUp() }
        let store = try setup.openColdStore()
        defer { store.shutdown() }
        let coldStartRSSBytes = currentResidentMemoryBytes()
        if idleSeconds > 0 {
            Thread.sleep(forTimeInterval: idleSeconds)
        }
        let idleRSSBytes = currentResidentMemoryBytes()
        return (coldStartRSSBytes, idleRSSBytes)
    }
}
