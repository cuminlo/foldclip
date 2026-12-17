import Foundation

enum PerfError: Error, CustomStringConvertible {
    case verification(String)
    case invalidScenario(String)

    var description: String {
        switch self {
        case .verification(let message):
            return message
        case .invalidScenario(let scenario):
            return "Unknown performance scenario: \(scenario)"
        }
    }
}

public enum PerfConfig {
    public static let defaultIdleSeconds: Double = 600
    public static let timingIterations = 300
    static let timingWarmupIterations = 2
    static let seedClipCount = 120
    static let visibleHistory = UInt32(20)
    static let foldGroupSize = UInt32(10)

    public static func idleSeconds(
        environment: [String: String] = ProcessInfo.processInfo.environment
    ) -> Double {
        guard let raw = environment["FOLDCLIP_PERF_IDLE_SECONDS"],
              let value = Double(raw),
              value >= 0
        else {
            return defaultIdleSeconds
        }
        return value
    }

    static func seedText(_ index: Int) -> String {
        "seed clip \(index) needle-\(index % 7) project-\(index % 13) lorem ipsum dolor sit amet consectetur adipiscing elit"
    }
}

enum PerfClock {
    static func milliseconds(_ operation: () throws -> Void) rethrows -> Double {
        let start = ContinuousClock.now
        try operation()
        let duration = start.duration(to: .now)
        let seconds = Double(duration.components.seconds)
        let attoseconds = Double(duration.components.attoseconds)
        return (seconds + attoseconds / 1e18) * 1000
    }

    static func minimumMilliseconds(
        iterations: Int = PerfConfig.timingIterations,
        warmup: Int = PerfConfig.timingWarmupIterations,
        prepare: (() throws -> Void)? = nil,
        _ operation: () throws -> Void
    ) rethrows -> Double {
        for _ in 0..<warmup {
            try prepare?()
            try operation()
        }
        var best = Double.infinity
        for _ in 0..<iterations {
            try prepare?()
            best = min(best, try milliseconds(operation))
        }
        return best
    }
}
