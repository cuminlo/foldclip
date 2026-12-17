import AppKit
import FoldclipCoreBridge

final class PerfAutoPaste: AutoPasteControlling {
    func autoPaste(_ request: AutoPasteRequest) -> AutoPasteOutcome {
        AutoPasteOutcome(delivery: .clipboardAndPaste, notice: nil, promotedRelativePath: nil, changeCount: 0)
    }

    func fillClipboardOnly(_ request: AutoPasteRequest) -> AutoPasteOutcome {
        AutoPasteOutcome(delivery: .clipboardOnly, notice: nil, promotedRelativePath: nil, changeCount: 0)
    }

    func sequentialPaste(
        _ request: AutoPasteRequest,
        destination: SequentialPasteDestination,
        completion: @escaping @MainActor (AutoPasteOutcome) -> Void
    ) {
        let delivery: AutoPasteDelivery = destination == .clipboardOnly ? .clipboardOnly : .clipboardAndPaste
        completion(AutoPasteOutcome(delivery: delivery, notice: nil, promotedRelativePath: nil, changeCount: 0))
    }
}

final class PerfApplicationProvider: FrontmostApplicationProviding {
    var frontmostApplication: SourceApplication? = SourceApplication(
        bundleIdentifier: "com.example.editor",
        localizedName: "Editor"
    )
}

final class PerfFocusRestorer: FrontmostApplicationRestoring {
    func rememberFrontmostApplication(_ application: SourceApplication?) {}

    func restoreFrontmostApplication() -> Bool {
        true
    }
}

final class PerfScreensProvider: PanelScreenProviding {
    var panelScreens: [PanelScreen] = [
        PanelScreen(
            frame: CGRect(x: 0, y: 0, width: 1440, height: 900),
            visibleFrame: CGRect(x: 0, y: 25, width: 1440, height: 875)
        ),
    ]
}

final class PerfMouseLocationProvider: MouseLocationProviding {
    var mouseLocation: CGPoint = CGPoint(x: 720, y: 500)
}
