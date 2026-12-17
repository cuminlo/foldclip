import AppKit
import FoldclipCoreBridge

@MainActor
public final class PerformanceFixture {
    private let workspace: PerfWorkspace
    let store: FoldclipStore
    let state: PanelNavigationState
    let controller: FloatingPanelController

    private var captureCounter = 0
    private var searchToggle = false

    public init() throws {
        let workspace = try PerfWorkspace(suitePrefix: "foldclip.perf")
        self.workspace = workspace
        let preferences = workspace.preferences
        let store = try workspace.openStore(cacheName: "cache")
        try workspace.configureAndSeed(store)
        store.refresh()
        self.store = store

        let state = PanelNavigationState(dataSource: PanelNavigationState.DataSource(
            searchClips: { try store.search($0) },
            searchSnippets: { try store.searchSnippets($0) },
            foldGroupClips: { try store.foldGroupClips(groupIndex: $0) }
        ))
        self.state = state

        var dependencies = FloatingPanelController.Dependencies(
            store: store,
            preferences: preferences,
            autoPaste: PerfAutoPaste(),
            frontmostApplication: PerfApplicationProvider(),
            focusRestorer: PerfFocusRestorer()
        )
        dependencies.screens = PerfScreensProvider()
        dependencies.mouseLocation = PerfMouseLocationProvider()
        dependencies.textCursor = nil
        dependencies.scheduleDelay = { _, _ in {} }
        let controller = FloatingPanelController(
            state: state,
            dependencies: dependencies,
            preview: PreviewPopoverController(contentLoader: .immediate)
        )
        self.controller = controller
        controller.syncStore()
        state.prepareForDisplay(mode: .history)
        guard !state.rows.isEmpty else {
            throw PerfError.verification("Performance fixture produced no initial rows")
        }
    }

    public func warmUpPanel() {
        controller.show(mode: .history)
        precondition(!state.rows.isEmpty, "panel open produced no rows")
        controller.hide(restoreFocus: false)
    }

    public func panelOpenIteration() {
        controller.hide(restoreFocus: false)
        controller.show(mode: .history)
        precondition(!state.rows.isEmpty, "panel open produced no rows")
    }

    public func resetSearch() {
        state.setSearchText("")
    }

    public func searchIteration() {
        let query = searchToggle ? "needle" : "clip 42"
        searchToggle.toggle()
        state.setSearchText(query)
        guard let results = state.searchResults, !results.clips.isEmpty else {
            preconditionFailure("search '\(query)' returned no clips")
        }
    }

    public func captureIteration() throws {
        captureCounter += 1
        let text = "perf copy \(captureCounter) capture-token-\(captureCounter)"
        _ = try store.capture(.text(text, .disabled))
        store.refresh()
        guard store.overview?.visibleHistory.contains(where: { $0.previewText == text }) == true else {
            throw PerfError.verification("captured clip did not appear in the visible history window")
        }
    }

    public func cleanUp() {
        controller.hide(restoreFocus: false)
        store.shutdown()
        workspace.cleanUp()
    }
}
