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
            Section("启动") {
                Toggle("登录时自动启动 Foldclip", isOn: Binding(
                    get: { model.launchAtLoginEnabled },
                    set: { model.setLaunchAtLogin($0) }
                ))
                .help("通过 macOS 登录项管理（系统设置 › 通用 › 登录项）。")
            }
            Section("同步文件夹") {
                LabeledContent("位置") {
                    HStack(spacing: 8) {
                        Text(model.syncFolderPath ?? "不可用")
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .textSelection(.enabled)
                            .frame(maxWidth: 320, alignment: .trailing)
                        Button("选择…") { chooseSyncFolder() }
                        Button("在 Finder 中显示") { model.revealSyncFolderInFinder() }
                    }
                }
                Text("剪贴条目与片段均以普通文件存放在此目录中，可配合任意文件同步工具跨设备同步。")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                HStack {
                    Button("立即对账") { perform(model) { try model.reconcileNow() } }
                        .help("当其他设备修改了同步文件夹内容后，重新扫描并更新本机缓存。")
                    if model.preferences.preferences.customSyncFolderPath != nil {
                        Button("恢复默认位置") { model.useDefaultSyncFolder() }
                    }
                }
                if let notice = model.syncFolderNotice {
                    Label(notice, systemImage: "info.circle")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .textSelection(.enabled)
                }
            }
            Section("悬浮面板") {
                Picker("默认弹出位置", selection: model.preferences.preferenceBinding(\.panelPositionMode)) {
                    Text("跟随光标").tag(PanelPositionMode.followCursor)
                    Text("屏幕居中").tag(PanelPositionMode.screenCenter)
                    Text("菜单栏下方").tag(PanelPositionMode.belowMenuBar)
                }
            }
            Section("粘贴行为") {
                Toggle("选中条目后自动粘贴", isOn: model.preferences.preferenceBinding(\.autoPasteEnabled))
                Toggle("粘贴历史条目后移至顶部", isOn: model.preferences.preferenceBinding(\.promoteOnPaste))
                if model.preferences.preferences.autoPasteEnabled {
                    LabeledContent("辅助功能权限") {
                        HStack(spacing: 6) {
                            Image(systemName: model.accessibilityTrusted ? "checkmark.circle.fill" : "exclamationmark.triangle.fill")
                                .foregroundStyle(model.accessibilityTrusted ? .green : .orange)
                            Text(model.accessibilityTrusted ? "已授权" : "需要授权以启用自动粘贴")
                            if !model.accessibilityTrusted {
                                Button("打开隐私设置…") { model.openAccessibilitySettings() }
                            }
                        }
                    }
                    .help("重新激活 Foldclip 时会自动刷新权限状态。")
                }
            }
            ErrorFooter(model: model)
        }
        .formStyle(.grouped)
    }

    private func chooseSyncFolder() {
        let panel = NSOpenPanel()
        panel.title = "选择同步文件夹"
        panel.prompt = "使用此目录"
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
            Section("悬浮面板") {
                numberField(.defaultVisibleHistory, help: "直接展开显示的历史条目数量，超出部分归入折叠组。")
                numberField(.foldGroupSize, help: "每个折叠组包含的历史条目数量。")
            }
            Section {
                numberField(.maxItems, help: "同步文件夹中最多保留的历史条目数，0 表示不限制。")
                numberField(.maxAgeDays, help: "自动清理超过指定天数的历史条目，0 表示不限制。")
                numberField(.maxImageSizeMb, help: "超过此体积的图片将跳过录制。")
                numberField(.maxTextSizeMb, help: "超过此体积的文本将跳过录制。")
            } header: {
                Text("历史保留策略")
            } footer: {
                Text("以上限制写入同步文件夹中的 config.toml，所有共享该目录的设备均会生效。")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            if !model.configWarnings.isEmpty {
                Section("配置警告") {
                    ForEach(model.configWarnings, id: \.self) { warning in
                        Label("\(warning.field): \(warning.message)", systemImage: "exclamationmark.triangle")
                            .foregroundStyle(.secondary)
                    }
                }
            }
            Section("外观") {
                Picker("主题", selection: Binding(
                    get: { model.preferences.preferences.theme },
                    set: { model.setTheme($0) }
                )) {
                    Text("跟随系统").tag(Theme.system)
                    Text("浅色").tag(Theme.light)
                    Text("深色").tag(Theme.dark)
                }
                .pickerStyle(.segmented)
                .frame(maxWidth: 280)
            }
            Section("搜索与提示") {
                Toggle("在历史面板搜索时同时匹配片段", isOn: model.preferences.preferenceBinding(\.includeSnippetsInHistorySearch))
                Toggle("搜索框为空时允许直接按数字键选择", isOn: model.preferences.preferenceBinding(\.plainNumberKeySelectionEnabled))
                Toggle("显示底部快捷键提示栏", isOn: model.preferences.preferenceBinding(\.showShortcutHints))
            }
            Section {
                HStack {
                    if model.isConfigDirty {
                        Button("应用") { perform(model) { try model.applySharedConfig() } }
                        Button("还原") { model.revertSharedConfig() }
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
            Section("全局快捷键") {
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
                Button("恢复默认") { model.restoreDefaultShortcuts() }
                    .disabled(model.preferences.preferences.hotkeys == HotkeyBindings())
                if let conflict = model.shortcutConflict {
                    Label(conflict.localizedDescription, systemImage: "exclamationmark.triangle")
                        .foregroundStyle(.orange)
                }
            } footer: {
                Text("点击录制按钮并看到「请按下快捷键…」后直接按下组合键。若组合键已被其他操作占用将被拒绝；点击清除按钮可禁用该快捷键。")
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
            Section("剪贴板") {
                Toggle("跳过系统标记为敏感的内容", isOn: model.preferences.preferenceBinding(\.respectSensitiveMarkers))
                    .help("自动忽略密码管理器等应用写入的临时密码与验证码。")
            }
            Section("伴生元数据录制") {
                Toggle("记录来源应用", isOn: model.preferences.preferenceBinding(\.recordSourceApplication))
                Toggle("记录设备名称", isOn: model.preferences.preferenceBinding(\.recordDeviceName))
                Text("以上信息会写入同步文件夹中对应的伴生元数据文件；关闭后不再向其他设备同步这些信息。")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            Section("排除以下应用") {
                ForEach(model.blockedBundleIdentifiers, id: \.self) { identifier in
                    HStack {
                        Image(systemName: "app.dashed")
                        Text(identifier)
                        Spacer()
                        Button("移除") { model.removeBlockedBundleIdentifier(identifier) }
                    }
                }
                HStack {
                    Button("添加应用…") { pickApplication() }
                    TextField("Bundle ID（如 com.example.app）", text: $draft.newBundleIdentifier)
                        .onSubmit(addManualIdentifier)
                    Button("添加") { addManualIdentifier() }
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
        panel.title = "选择要排除的应用"
        panel.prompt = "排除"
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
            Section("同步文件夹") {
                LabeledContent("位置") {
                    Text(model.syncFolderPath ?? "不可用")
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .textSelection(.enabled)
                }
                LabeledContent("磁盘占用") {
                    Text(ByteCountFormatter.string(fromByteCount: Int64(model.stats?.totalBytes ?? 0), countStyle: .file))
                }
                LabeledContent("历史条目") { Text("\(model.stats?.historyCount ?? 0)") }
                LabeledContent("置顶条目") { Text("\(model.stats?.pinnedCount ?? 0)") }
                LabeledContent("片段分组") { Text("\(model.stats?.snippetGroupCount ?? 0)") }
                LabeledContent("片段") { Text("\(model.stats?.snippetCount ?? 0)") }
                Button("立即对账") { perform(model) { try model.reconcileNow() } }
            }
            Section("本机缓存") {
                LabeledContent("位置") {
                    Text(model.cacheDirectoryPath)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .textSelection(.enabled)
                }
                LabeledContent("占用空间") {
                    Text(ByteCountFormatter.string(fromByteCount: model.localCacheBytes, countStyle: .file))
                }
                Button("重建本机缓存") { perform(model) { try model.rebuildLocalCache() } }
                    .help("根据同步文件夹重新建立搜索索引，缩略图会在后台重新生成。")
            }
            Section("同步工具忽略模板") {
                Text("复制推荐的忽略规则，避免同步工具同步 Foldclip 的临时文件与冲突副本。")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                HStack {
                    Button("复制 .gitignore") { model.copyGitignoreTemplate() }
                    Button("复制 .stignore") { model.copyStignoreTemplate() }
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
        model.lastError = FoldclipStore.userFacingErrorMessage(for: error)
    }
}
