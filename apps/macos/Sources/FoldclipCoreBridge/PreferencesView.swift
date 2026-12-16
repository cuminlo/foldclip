import AppKit
import SwiftUI
import UniformTypeIdentifiers

extension LocalPreferencesStore {
    /// Two-way binding onto one field of the persisted `LocalPreferences`.
    func preferenceBinding<T>(_ keyPath: WritableKeyPath<LocalPreferences, T>) -> Binding<T> {
        Binding(
            get: { self.preferences[keyPath: keyPath] },
            set: { value in self.update { $0[keyPath: keyPath] = value } }
        )
    }
}

/// Window-local state that is neither persisted nor part of the testable view model.
@MainActor
@Observable
final class PreferencesViewDraft {
    var selectedTab: PreferencesTab = .general
    /// Identifier typed by hand into the block-list field on the Privacy tab.
    var newBundleIdentifier = ""
}

/// Five-tab Preferences window backed by `PreferencesViewModel`.
struct PreferencesView: View {
    @Bindable var model: PreferencesViewModel
    @Bindable var draft: PreferencesViewDraft

    var body: some View {
        TabView(selection: $draft.selectedTab) {
            GeneralTab(model: model)
                .tabItem { Label(PreferencesTab.general.title, systemImage: "gearshape") }
                .tag(PreferencesTab.general)
            HistoryDisplayTab(model: model)
                .tabItem { Label(PreferencesTab.history.title, systemImage: "clock") }
                .tag(PreferencesTab.history)
            ShortcutsTab(model: model)
                .tabItem { Label(PreferencesTab.shortcuts.title, systemImage: "keyboard") }
                .tag(PreferencesTab.shortcuts)
            PrivacyTab(model: model, draft: draft)
                .tabItem { Label(PreferencesTab.privacy.title, systemImage: "hand.raised") }
                .tag(PreferencesTab.privacy)
            SyncStorageTab(model: model)
                .tabItem { Label(PreferencesTab.sync.title, systemImage: "externaldrive") }
                .tag(PreferencesTab.sync)
        }
        .frame(width: 640, height: 520)
        .padding(.top, 4)
        .onAppear {
            model.load()
        }
        .onChange(of: draft.selectedTab) { _, _ in
            model.clearShortcutConflict()
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            model.refreshAccessibilityStatus()
        }
    }
}

private struct GeneralTab: View {
    @Bindable var model: PreferencesViewModel

    var body: some View {
        Form {
            Section("Startup") {
                Toggle("Launch Foldclip at login", isOn: Binding(
                    get: { model.launchAtLoginEnabled },
                    set: { model.setLaunchAtLogin($0) }
                ))
                .help("Uses the macOS Login Items list (System Settings › General › Login Items).")
            }
            Section("Sync Folder") {
                LabeledContent("Location") {
                    HStack(spacing: 8) {
                        Text(model.syncFolderPath ?? "Unavailable")
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .textSelection(.enabled)
                            .frame(maxWidth: 320, alignment: .trailing)
                        Button("Choose…") { chooseSyncFolder() }
                        Button("Reveal in Finder") { model.revealSyncFolderInFinder() }
                    }
                }
                Text("Clips and Snippets are plain files inside this folder; sync it with any file sync tool to share them between devices.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                HStack {
                    Button("Reconcile Now") { perform(model) { try model.reconcileNow() } }
                        .help("Re-scans the Sync Folder into the Local Cache after another device changed it.")
                    if model.preferences.preferences.customSyncFolderPath != nil {
                        Button("Use Default Location") { model.useDefaultSyncFolder() }
                    }
                }
                if let notice = model.syncFolderNotice {
                    Label(notice, systemImage: "info.circle")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .textSelection(.enabled)
                }
            }
            Section("Panel") {
                Picker("Default position", selection: model.preferences.preferenceBinding(\.panelPositionMode)) {
                    Text("Follow the pointer").tag(PanelPositionMode.followCursor)
                    Text("Center of the screen").tag(PanelPositionMode.screenCenter)
                    Text("Below the menu bar").tag(PanelPositionMode.belowMenuBar)
                }
            }
            Section("Pasting") {
                Toggle("Paste the selected clip automatically", isOn: model.preferences.preferenceBinding(\.autoPasteEnabled))
                Toggle("Move a pasted History Clip back to the top", isOn: model.preferences.preferenceBinding(\.promoteOnPaste))
                if model.preferences.preferences.autoPasteEnabled {
                    LabeledContent("Accessibility access") {
                        HStack(spacing: 6) {
                            Image(systemName: model.accessibilityTrusted ? "checkmark.circle.fill" : "exclamationmark.triangle.fill")
                                .foregroundStyle(model.accessibilityTrusted ? .green : .orange)
                            Text(model.accessibilityTrusted ? "Granted" : "Required to paste automatically")
                            if !model.accessibilityTrusted {
                                Button("Open Privacy Settings…") { model.openAccessibilitySettings() }
                            }
                        }
                    }
                    .help("Updates whenever Foldclip becomes active again.")
                }
            }
            ErrorFooter(model: model)
        }
        .formStyle(.grouped)
    }

    private func chooseSyncFolder() {
        let panel = NSOpenPanel()
        panel.title = "Choose the Sync Folder"
        panel.prompt = "Use Folder"
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.canCreateDirectories = true
        panel.allowsMultipleSelection = false
        if let current = model.store.syncFolderURL {
            panel.directoryURL = current
        }
        panel.begin { [model] response in
            guard response == .OK, let url = panel.url else { return }
            model.switchSyncFolder(to: url)
        }
    }
}

private struct HistoryDisplayTab: View {
    @Bindable var model: PreferencesViewModel

    var body: some View {
        Form {
            Section("Panel") {
                numberField(.defaultVisibleHistory, help: "Clips shown before the rest fold into Fold Groups.")
                numberField(.foldGroupSize, help: "Clips inside each Fold Group.")
            }
            Section {
                numberField(.maxItems, help: "History Clips kept in the Sync Folder; 0 keeps everything.")
                numberField(.maxAgeDays, help: "Delete History Clips older than this many days; 0 keeps everything.")
                numberField(.maxImageSizeMb, help: "Larger images are skipped instead of recorded.")
                numberField(.maxTextSizeMb, help: "Larger texts are skipped instead of recorded.")
            } header: {
                Text("History retention")
            } footer: {
                Text("Written to config.toml inside the Sync Folder, so every device sharing the folder applies the same limits.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            if !model.configWarnings.isEmpty {
                Section("Configuration warnings") {
                    ForEach(model.configWarnings, id: \.self) { warning in
                        Label("\(warning.field): \(warning.message)", systemImage: "exclamationmark.triangle")
                            .foregroundStyle(.secondary)
                    }
                }
            }
            Section("Appearance") {
                Picker("Theme", selection: Binding(
                    get: { model.preferences.preferences.theme },
                    set: { model.setTheme($0) }
                )) {
                    Text("Follow System").tag(Theme.system)
                    Text("Light").tag(Theme.light)
                    Text("Dark").tag(Theme.dark)
                }
                .pickerStyle(.segmented)
                .frame(maxWidth: 280)
            }
            Section("Searching & hints") {
                Toggle("Search Snippets from the history panel", isOn: model.preferences.preferenceBinding(\.includeSnippetsInHistorySearch))
                Toggle("Select results with number keys while the search is empty", isOn: model.preferences.preferenceBinding(\.plainNumberKeySelectionEnabled))
                Toggle("Show the shortcut hint bar", isOn: model.preferences.preferenceBinding(\.showShortcutHints))
            }
            Section {
                HStack {
                    if model.isConfigDirty {
                        Button("Apply") { perform(model) { try model.applySharedConfig() } }
                        Button("Revert") { model.revertSharedConfig() }
                    }
                    Spacer()
                }
            } footer: {
                ErrorFooter(model: model)
            }
        }
        .formStyle(.grouped)
    }

    private func numberField(_ field: SharedConfigField, help: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            TextField(
                field.title,
                text: Binding(
                    get: { model.configForm[field] },
                    set: { model.updateField(field, $0) }
                )
            )
            .onSubmit { perform(model) { try model.applySharedConfig() } }
            .help(help)
            if let reason = model.issue(for: field) {
                Text(SharedConfigFormError(field: field, reason: reason).errorDescription ?? "")
                    .font(.caption)
                    .foregroundStyle(.red)
            }
        }
    }
}

private struct ShortcutsTab: View {
    @Bindable var model: PreferencesViewModel

    var body: some View {
        Form {
            Section("Global shortcuts") {
                ForEach(HotkeyAction.allCases, id: \.self) { action in
                    LabeledContent(action.title) {
                        ShortcutRecorderControl(
                            shortcut: model.shortcut(for: action),
                            isRecording: model.recordingAction == action,
                            monitor: model.recorder,
                            onRecord: { model.recordingAction = action },
                            onCapture: { shortcut in
                                model.recordingAction = nil
                                perform(model) { try model.assignShortcut(shortcut, to: action) }
                            },
                            onCancel: { model.recordingAction = nil },
                            onClear: { model.clearShortcut(for: action) }
                        )
                    }
                }
            }
            Section {
                Button("Restore Defaults") { model.restoreDefaultShortcuts() }
                    .disabled(model.preferences.preferences.hotkeys == HotkeyBindings())
                if let conflict = model.shortcutConflict {
                    Label(conflict.localizedDescription, systemImage: "exclamationmark.triangle")
                        .foregroundStyle(.orange)
                }
            } footer: {
                Text("Press the combination while a recorder shows “Press keys…”. Foldclip refuses a combination another group already uses; Clear disables a group.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        }
        .formStyle(.grouped)
    }
}

private struct PrivacyTab: View {
    @Bindable var model: PreferencesViewModel
    @Bindable var draft: PreferencesViewDraft

    var body: some View {
        Form {
            Section("Clipboard") {
                Toggle("Skip content the system marks as sensitive", isOn: model.preferences.preferenceBinding(\.respectSensitiveMarkers))
                    .help("Temporary passwords and verification codes from apps that opt in are never recorded.")
            }
            Section("Record with each clip") {
                Toggle("Source application", isOn: model.preferences.preferenceBinding(\.recordSourceApplication))
                Toggle("Device name", isOn: model.preferences.preferenceBinding(\.recordDeviceName))
                Text("Both are written to the clip's Sidecar file inside the Sync Folder; turn them off to keep that metadata off other devices.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            Section("Never record from these applications") {
                ForEach(model.blockedBundleIdentifiers, id: \.self) { identifier in
                    HStack {
                        Image(systemName: "app.dashed")
                        Text(identifier)
                        Spacer()
                        Button("Remove") { model.removeBlockedBundleIdentifier(identifier) }
                    }
                }
                HStack {
                    Button("Add Application…") { pickApplication() }
                    TextField("bundle.identifier", text: $draft.newBundleIdentifier)
                        .onSubmit(addManualIdentifier)
                    Button("Add") { addManualIdentifier() }
                        .disabled(draft.newBundleIdentifier.trimmingCharacters(in: .whitespaces).isEmpty)
                }
            }
            ErrorFooter(model: model)
        }
        .formStyle(.grouped)
    }

    private func addManualIdentifier() {
        guard model.addBlockedBundleIdentifier(draft.newBundleIdentifier) else { return }
        draft.newBundleIdentifier = ""
    }

    private func pickApplication() {
        let panel = NSOpenPanel()
        panel.title = "Choose an Application"
        panel.prompt = "Block"
        panel.canChooseDirectories = false
        panel.canChooseFiles = true
        panel.allowsMultipleSelection = true
        panel.allowedContentTypes = [.applicationBundle]
        panel.directoryURL = URL(fileURLWithPath: "/Applications", isDirectory: true)
        panel.begin { [model] response in
            guard response == .OK else { return }
            model.addBlockedApplications(at: panel.urls)
        }
    }
}

private struct SyncStorageTab: View {
    @Bindable var model: PreferencesViewModel

    var body: some View {
        Form {
            Section("Sync Folder") {
                LabeledContent("Location") {
                    Text(model.syncFolderPath ?? "Unavailable")
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .textSelection(.enabled)
                }
                LabeledContent("Disk usage") {
                    Text(ByteCountFormatter.string(fromByteCount: Int64(model.stats?.totalBytes ?? 0), countStyle: .file))
                }
                LabeledContent("History Clips") { Text("\(model.stats?.historyCount ?? 0)") }
                LabeledContent("Pinned Clips") { Text("\(model.stats?.pinnedCount ?? 0)") }
                LabeledContent("Snippet Groups") { Text("\(model.stats?.snippetGroupCount ?? 0)") }
                LabeledContent("Snippets") { Text("\(model.stats?.snippetCount ?? 0)") }
                Button("Reconcile Now") { perform(model) { try model.reconcileNow() } }
            }
            Section("Local Cache") {
                LabeledContent("Location") {
                    Text(model.cacheDirectoryPath)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .textSelection(.enabled)
                }
                LabeledContent("Size") {
                    Text(ByteCountFormatter.string(fromByteCount: model.localCacheBytes, countStyle: .file))
                }
                Button("Rebuild Local Cache") { perform(model) { try model.rebuildLocalCache() } }
                    .help("Re-indexes the Sync Folder; thumbnails are regenerated in the background.")
            }
            Section("Sync tool templates") {
                Text("Copy the recommended ignore rules so the sync tool skips Foldclip's temporary files and conflict copies.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                HStack {
                    Button("Copy .gitignore") { model.copyGitignoreTemplate() }
                    Button("Copy .stignore") { model.copyStignoreTemplate() }
                }
            }
            ErrorFooter(model: model)
        }
        .formStyle(.grouped)
        .onAppear {
            model.refreshStorage()
        }
    }
}

/// Shows the last error or the last status message of whichever tab acted.
private struct ErrorFooter: View {
    @Bindable var model: PreferencesViewModel

    var body: some View {
        if let error = model.lastError {
            Label(error, systemImage: "exclamationmark.triangle")
                .foregroundStyle(.red)
                .textSelection(.enabled)
        } else if let status = model.statusMessage {
            Label(status, systemImage: "checkmark.circle")
                .foregroundStyle(.secondary)
        }
    }
}

/// Runs a throwing view-model operation, landing any failure in the shared error footer.
@MainActor
private func perform(_ model: PreferencesViewModel, _ operation: () throws -> Void) {
    do {
        try operation()
    } catch {
        model.lastError = error.localizedDescription
    }
}
