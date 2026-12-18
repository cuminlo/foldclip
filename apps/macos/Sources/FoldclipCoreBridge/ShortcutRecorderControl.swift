import AppKit
import SwiftUI

/// Result of feeding a key-down event to a recording `ShortcutRecorderControl`.
public enum ShortcutRecordingOutcome: Equatable, Sendable {
    /// The pressed combination, validated by `HotkeyShortcut(keyEvent:)`.
    case captured(HotkeyShortcut)
    /// Esc without modifiers abandons the recording.
    case cancelled
}

/// Owns the local `NSEvent` key-down monitor used while a shortcut is being recorded. The
/// first combination pressed in this window is captured (Esc cancels); modifiers alone (⌘, ⌥,
/// ⌃, ⇧ generate flag-change events, not key-down) keep the recording open. Lives in the
/// preferences view model so the monitor survives view re-renders.
@MainActor
@Observable
public final class ShortcutRecorderMonitor {
    /// Virtual key code of Esc (`kVK_Escape`); spelled out to avoid linking Carbon.
    public static let escapeKeyCode: UInt16 = 53

    @ObservationIgnored private var monitor: Any?
    @ObservationIgnored private var activeOwner: AnyHashable?
    private var onCapture: ((HotkeyShortcut) -> Void)?
    private var onCancel: (() -> Void)?

    public init() {}

    public var isActive: Bool {
        monitor != nil
    }

    deinit {
        if let monitor {
            NSEvent.removeMonitor(monitor)
        }
    }

    /// Interprets one key-down event during a recording. `nil` means the event does not end the
    /// recording (a bare modifier or a key the hotkey layer would refuse).
    public static func outcome(for event: NSEvent) -> ShortcutRecordingOutcome? {
        let modifiers = event.modifierFlags.intersection([.command, .option, .control, .shift])
        if event.keyCode == escapeKeyCode, modifiers.isEmpty {
            return .cancelled
        }
        return HotkeyShortcut(keyEvent: event).map { .captured($0) }
    }

    public func start(onCapture: @escaping (HotkeyShortcut) -> Void, onCancel: @escaping () -> Void) {
        startMonitor(owner: nil, onCapture: onCapture, onCancel: onCancel)
    }

    public func start(
        owner: AnyHashable,
        onCapture: @escaping (HotkeyShortcut) -> Void,
        onCancel: @escaping () -> Void
    ) {
        startMonitor(owner: owner, onCapture: onCapture, onCancel: onCancel)
    }

    public func stop(owner: AnyHashable) {
        guard activeOwner == owner else { return }
        stop()
    }

    private func startMonitor(
        owner: AnyHashable?,
        onCapture: @escaping (HotkeyShortcut) -> Void,
        onCancel: @escaping () -> Void
    ) {
        stop()
        activeOwner = owner
        self.onCapture = onCapture
        self.onCancel = onCancel
        // Local monitors are invoked on the main thread while the event is dispatched.
        monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
            guard let outcome = MainActor.assumeIsolated({ Self.outcome(for: event) }) else {
                return event
            }
            MainActor.assumeIsolated { self?.finish(outcome) }
            return nil
        }
    }

    public func stop() {
        activeOwner = nil
        onCapture = nil
        onCancel = nil
        guard let monitor else { return }
        NSEvent.removeMonitor(monitor)
        self.monitor = nil
    }

    private func finish(_ outcome: ShortcutRecordingOutcome) {
        let capture = onCapture
        let cancel = onCancel
        stop()
        switch outcome {
        case .captured(let shortcut): capture?(shortcut)
        case .cancelled: cancel?()
        }
    }
}

/// Records one global hotkey. While recording, `monitor` listens for the combination pressed.
public struct ShortcutRecorderControl: View {
    private let shortcut: HotkeyShortcut?
    private let isRecording: Bool
    private let monitor: ShortcutRecorderMonitor
    private let owner: AnyHashable
    private let onRecord: () -> Void
    private let onCapture: (HotkeyShortcut) -> Void
    private let onCancel: () -> Void
    private let onClear: () -> Void

    public init(
        shortcut: HotkeyShortcut?,
        isRecording: Bool,
        monitor: ShortcutRecorderMonitor,
        owner: AnyHashable = AnyHashable(0),
        onRecord: @escaping () -> Void,
        onCapture: @escaping (HotkeyShortcut) -> Void,
        onCancel: @escaping () -> Void,
        onClear: @escaping () -> Void
    ) {
        self.shortcut = shortcut
        self.isRecording = isRecording
        self.monitor = monitor
        self.owner = owner
        self.onRecord = onRecord
        self.onCapture = onCapture
        self.onCancel = onCancel
        self.onClear = onClear
    }

    public var body: some View {
        HStack(spacing: FoldclipTheme.Spacing.xs) {
            Button {
                onRecord()
            } label: {
                KeycapBadge(
                    isRecording ? "请按下快捷键…" : (shortcut?.displayString ?? "录制快捷键"),
                    isHighlighted: isRecording,
                    minWidth: 120,
                    size: .regular
                )
                .contentShape(RoundedRectangle(cornerRadius: FoldclipTheme.Radius.keycap, style: .continuous))
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("recordShortcut")
            if shortcut != nil {
                Button {
                    onClear()
                } label: {
                    Image(systemName: "xmark.circle.fill")
                        .font(.system(size: 13))
                        .foregroundStyle(.secondary)
                }
                .buttonStyle(.plain)
                .help("清除此快捷键")
                .accessibilityLabel("清除快捷键")
                .disabled(isRecording)
            }
        }
        .onChange(of: isRecording, initial: true) { _, recording in
            if recording {
                monitor.start(owner: owner, onCapture: onCapture, onCancel: onCancel)
            } else {
                monitor.stop(owner: owner)
            }
        }
        .onDisappear {
            monitor.stop(owner: owner)
        }
    }
}
