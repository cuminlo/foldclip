import os

/// Instruments signpost intervals for the user-perceptible latency phases.
///
/// Open the intervals in Instruments with the `com.foldclip.app` subsystem and the
/// `Performance` category to attribute latency to panel open, search, and copy write.
enum PerfSignposts {
    private static let signposter = OSSignposter(subsystem: "com.foldclip.app", category: "Performance")

    static func beginPanelOpen() -> OSSignpostIntervalState {
        signposter.beginInterval("PanelOpen")
    }

    static func endPanelOpen(_ state: OSSignpostIntervalState) {
        signposter.endInterval("PanelOpen", state)
    }

    static func beginSearch() -> OSSignpostIntervalState {
        signposter.beginInterval("Search")
    }

    static func endSearch(_ state: OSSignpostIntervalState) {
        signposter.endInterval("Search", state)
    }

    static func beginCapture() -> OSSignpostIntervalState {
        signposter.beginInterval("Capture")
    }

    static func endCapture(_ state: OSSignpostIntervalState) {
        signposter.endInterval("Capture", state)
    }
}
