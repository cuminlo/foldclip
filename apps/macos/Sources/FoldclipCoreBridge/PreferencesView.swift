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

/// Five-category Settings window backed by `PreferencesViewModel`.
struct PreferencesView: View {
    @Bindable var model: PreferencesViewModel
    @Bindable var draft: PreferencesViewDraft

    private var sidebarSelection: Binding<PreferencesTab?> {
        Binding(
            get: { draft.selectedTab },
            set: { next in
                if let next {
                    draft.selectedTab = next
                }
            }
        )
    }

    var body: some View {
        NavigationSplitView {
            List(PreferencesTab.allCases, id: \.self, selection: sidebarSelection) { tab in
                Label(tab.title, systemImage: tab.systemImage)
                    .tag(tab)
            }
            .listStyle(.sidebar)
            .navigationSplitViewColumnWidth(min: 184, ideal: 192, max: 200)
        } detail: {
            detailView
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .navigationSplitViewStyle(.balanced)
        .toolbar(removing: .sidebarToggle)
        .onAppear {
            model.load()
        }
        .onChange(of: draft.selectedTab) { _, _ in
            model.clearShortcutConflict()
            model.recordingAction = nil
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            model.refreshAccessibilityStatus()
        }
    }

    @ViewBuilder
    private var detailView: some View {
        switch draft.selectedTab {
        case .general:
            GeneralTab(model: model)
        case .history:
            HistoryDisplayTab(model: model)
        case .shortcuts:
            ShortcutsTab(model: model)
        case .privacy:
            PrivacyTab(model: model, draft: draft)
        case .sync:
            SyncStorageTab(model: model)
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
                VStack(alignment: .leading, spacing: FoldclipTheme.Spacing.sm) {
                    HStack(spacing: FoldclipTheme.Spacing.sm) {
                        MonospacedPathText(model.syncFolderPath ?? "不可用")
                            .frame(maxWidth: .infinity, alignment: .leading)
                        Button("在 Finder 中显示") { model.revealSyncFolderInFinder() }
                            .disabled(model.syncFolderPath == nil)
                    }
                    HStack(spacing: FoldclipTheme.Spacing.sm) {
                        Button("选择目录…") { chooseSyncFolder() }
                            .disabled(model.isImporting)
                        if model.preferences.preferences.customSyncFolderPath != nil {
                            Button("恢复默认") { model.useDefaultSyncFolder() }
                                .disabled(model.isImporting)
                        }
                    }
                }
                Text("剪贴条目与片段均以普通文件存放在此目录中，可配合任意文件同步工具跨设备同步。")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                if let notice = model.syncFolderNotice {
                    Label(notice, systemImage: "info.circle")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .textSelection(.enabled)
                }
            }
            Section("悬浮面板") {
                Picker("默认弹出位置", selection: Binding(
                    get: { model.panelPositionMode },
                    set: { model.setPanelPositionMode($0) }
                )) {
                    ForEach(PanelPositionMode.allCases, id: \.self) { mode in
                        Text(mode.title).tag(mode)
                    }
                }
            }
            Section("粘贴行为") {
                Toggle("选中条目后自动粘贴", isOn: model.preferences.preferenceBinding(\.autoPasteEnabled))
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
                VStack(alignment: .leading, spacing: 4) {
                    Toggle("同步新增的条目自动写入剪贴板", isOn: model.preferences.preferenceBinding(\.syncAutoCopyEnabled))
                    Text("其他设备同步到本机、并成为最新历史条目的条目会自动写入系统剪贴板，可直接按 ⌘V 粘贴；不会自动发送粘贴快捷键。")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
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

private struct ConfigFooterModifier: ViewModifier {
    func body(content: Content) -> some View {
        content
            .font(.caption)
            .foregroundStyle(.secondary)
            .multilineTextAlignment(.leading)
            .frame(maxWidth: .infinity, alignment: .leading)
    }
}

private struct HistoryDisplayTab: View {
    @Bindable var model: PreferencesViewModel

    var body: some View {
        VStack(spacing: 0) {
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
                        .modifier(ConfigFooterModifier())
                }
                Section {
                    Toggle("粘贴历史条目后移至顶部", isOn: Binding(
                        get: { model.configForm.moveToTopOnPaste },
                        set: { model.configForm.moveToTopOnPaste = $0 }
                    ))
                } footer: {
                    Text("此开关写入同步文件夹中的 config.toml，所有共享该目录的设备均会生效。")
                        .modifier(ConfigFooterModifier())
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
                ErrorFooter(model: model)
            }
            .formStyle(.grouped)

            Divider()

            HStack(spacing: FoldclipTheme.Spacing.sm) {
                if model.isConfigDirty {
                    Text("有未保存的共享配置更改")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
                Spacer()
                Button("还原") { model.revertSharedConfig() }
                    .disabled(!model.isConfigDirty)
                Button("应用") { perform(model) { try model.applySharedConfig() } }
                    .buttonStyle(.borderedProminent)
                    .disabled(!model.isConfigDirty || !model.configForm.isValid)
            }
            .padding(.horizontal, FoldclipTheme.Spacing.lg)
            .padding(.vertical, FoldclipTheme.Spacing.md)
        }
    }

    private func numberField(_ field: SharedConfigField, help: String) -> some View {
        VStack(alignment: .leading, spacing: FoldclipTheme.Spacing.xs) {
            LabeledContent(field.title) {
                HStack(spacing: FoldclipTheme.Spacing.xs) {
                    TextField(
                        "",
                        text: Binding(
                            get: { model.configForm[field] },
                            set: { model.updateField(field, $0) }
                        )
                    )
                    .labelsHidden()
                    .textFieldStyle(.roundedBorder)
                    .multilineTextAlignment(.trailing)
                    .monospacedDigit()
                    .frame(width: 84)
                    .onSubmit { perform(model) { try model.applySharedConfig() } }
                    .help(help)
                    Text(field.unitLabel)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .frame(width: 24, alignment: .leading)
                }
            }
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
                            owner: action,
                            onRecord: { model.recordingAction = action },
                            onCapture: { shortcut in
                                model.commitRecordedShortcut(shortcut, for: action)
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
                VStack(alignment: .leading, spacing: FoldclipTheme.Spacing.xs) {
                    Text("点击录制并看到「请按下快捷键…」后按下组合键，Esc 取消。")
                    Text("组合键已被占用会被拒绝；点右侧 ⊗ 清除即禁用该快捷键。")
                }
                .font(.caption)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.leading)
                .frame(maxWidth: .infinity, alignment: .leading)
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
                    let info = model.resolvedBlockedApplications[identifier]
                    HStack(spacing: FoldclipTheme.Spacing.sm) {
                        Group {
                            if let icon = info?.icon {
                                Image(nsImage: icon)
                                    .resizable()
                                    .interpolation(.high)
                                    .frame(width: 18, height: 18)
                            } else {
                                Image(systemName: "app.dashed")
                                    .font(.system(size: 14))
                                    .foregroundStyle(.secondary)
                                    .frame(width: 18, height: 18)
                            }
                        }
                        if let displayName = info?.displayName {
                            VStack(alignment: .leading, spacing: 1) {
                                Text(displayName)
                                    .lineLimit(1)
                                Text(identifier)
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                    .lineLimit(1)
                                    .textSelection(.enabled)
                            }
                        } else {
                            Text(identifier)
                                .lineLimit(1)
                                .textSelection(.enabled)
                        }
                        Spacer()
                        Button("移除") { model.removeBlockedBundleIdentifier(identifier) }
                    }
                }
                HStack(spacing: FoldclipTheme.Spacing.sm) {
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
        .onAppear {
            model.resolveBlockedApplications()
        }
        .onDisappear {
            model.clearResolvedBlockedApplications()
        }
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
                    MonospacedPathText(model.syncFolderPath ?? "不可用")
                }
                statRow("磁盘占用", value: ByteCountFormatter.string(fromByteCount: Int64(model.stats?.totalBytes ?? 0), countStyle: .file))
                statRow("历史条目", value: "\(model.stats?.historyCount ?? 0)")
                statRow("置顶条目", value: "\(model.stats?.pinnedCount ?? 0)")
                statRow("片段分组", value: "\(model.stats?.snippetGroupCount ?? 0)")
                statRow("片段", value: "\(model.stats?.snippetCount ?? 0)")
                Button("重新扫描同步目录") { model.rescanSyncFolder() }
                    .disabled(model.syncFolderPath == nil)
                    .help("在后台重新扫描同步文件夹并更新本机缓存，不阻塞界面。")
            }
            Section("本机缓存") {
                LabeledContent("位置") {
                    MonospacedPathText(model.cacheDirectoryPath)
                }
                statRow("占用空间", value: ByteCountFormatter.string(fromByteCount: model.localCacheBytes, countStyle: .file))
                Button("重建本机缓存") { perform(model) { try model.rebuildLocalCache() } }
                    .disabled(model.isImportBusy)
                    .help("根据同步文件夹重新建立搜索索引，缩略图会在后台重新生成。")
                Text("仅存本机的文件引用历史（File Clip）保存在本机缓存中，重建本机缓存或切换同步文件夹时会一并清空。")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            Section("数据导入") {
                Text("单向只读导入第三方剪贴板数据，不会修改源文件。")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                HStack(spacing: FoldclipTheme.Spacing.sm) {
                    if model.isMaccyImportAvailable {
                        Button("从 Maccy 导入") { beginMaccyImport() }
                            .disabled(model.isImportBusy)
                    }
                    if model.isClipyImportAvailable {
                        Button("从 Clipy 导入") { beginClipyImport() }
                            .disabled(model.isImportBusy)
                    }
                    Button("导入 Clipy snippets.xml…") { chooseClipySnippetsFile() }
                        .disabled(model.isImportBusy)
                }
                if model.isImportBusy {
                    HStack(spacing: FoldclipTheme.Spacing.sm) {
                        ProgressView()
                            .controlSize(.small)
                        Text(model.importProgressMessage ?? "正在导入数据…")
                            .font(.callout)
                            .foregroundStyle(.secondary)
                    }
                }
                if model.maccyImportNeedsAuthorization {
                    Text("无法直接读取 Maccy 数据，点击「从 Maccy 导入」后将打开文件选择器，请选择 Storage.sqlite 以授权访问。")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
                if model.clipyImportNeedsAuthorization {
                    Text("无法直接读取 Clipy 数据，点击「从 Clipy 导入」后将打开文件选择器，请选择 sqlite.db 以授权访问。")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
                if model.isClipyLegacyRealmDetected {
                    Text("检测到旧版 Clipy 数据文件 default.realm。旧版 Realm 数据库不支持直接读取，请在 Clipy 中导出 snippets.xml 后使用上方「导入 Clipy snippets.xml…」导入。")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
                if let importSummary = model.importSummaryMessage {
                    Label(importSummary, systemImage: "checkmark.circle")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .textSelection(.enabled)
                }
                if let importError = model.importErrorMessage {
                    Label(importError, systemImage: "exclamationmark.triangle")
                        .font(.callout)
                        .foregroundStyle(.red)
                        .textSelection(.enabled)
                }
            }
            Section("同步工具忽略模板") {
                Text("复制推荐的忽略规则，避免同步工具同步 Foldclip 的临时文件与冲突副本。")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                HStack(spacing: FoldclipTheme.Spacing.sm) {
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
        .externalImportAlert(
            title: "从 Maccy 导入",
            isPresented: $model.isMaccyImportPresented,
            prompt: model.maccyImportPromptMessage,
            cancel: model.cancelMaccyImport,
            confirm: {
                model.isMaccyImportPresented = false
                model.startMaccyImport()
            }
        )
        .externalImportAlert(
            title: "从 Clipy 导入",
            isPresented: $model.isClipyImportPresented,
            prompt: model.clipyImportPromptMessage,
            cancel: model.cancelClipyImport,
            confirm: {
                model.isClipyImportPresented = false
                model.startClipyImport()
            }
        )
    }

    private func statRow(_ title: String, value: String) -> some View {
        LabeledContent(title) {
            Text(value)
                .monospacedDigit()
        }
    }

    private func beginMaccyImport() {
        beginDatabaseImport(
            needsAuthorization: model.maccyImportNeedsAuthorization,
            chooseFile: chooseMaccyDatabaseFile,
            prepare: { _ = try await model.prepareMaccyImport() },
            present: { model.isMaccyImportPresented = true },
            isAuthorizationError: { error in
                guard case MaccyImportError.authorizationRequired = error else { return false }
                return true
            }
        )
    }

    private func beginDatabaseImport(
        needsAuthorization: Bool,
        chooseFile: @escaping @MainActor () -> Void,
        prepare: @escaping @MainActor () async throws -> Void,
        present: @escaping @MainActor () -> Void,
        isAuthorizationError: @escaping (Error) -> Bool
    ) {
        if needsAuthorization {
            chooseFile()
            return
        }
        Task { @MainActor in
            do {
                try await prepare()
                present()
            } catch where isAuthorizationError(error) {
                chooseFile()
            } catch {
                // The view model publishes the user-facing message in `importErrorMessage`.
            }
        }
    }

    private func makeImportOpenPanel(
        title: String,
        prompt: String,
        directoryURL: URL? = nil,
        allowedContentTypes: [UTType]? = nil
    ) -> NSOpenPanel {
        let panel = NSOpenPanel()
        panel.title = title
        panel.prompt = prompt
        panel.canChooseDirectories = false
        panel.canChooseFiles = true
        panel.allowsMultipleSelection = false
        panel.directoryURL = directoryURL
        if let allowedContentTypes {
            panel.allowedContentTypes = allowedContentTypes
        }
        return panel
    }

    private func beginClipyImport() {
        beginDatabaseImport(
            needsAuthorization: model.clipyImportNeedsAuthorization,
            chooseFile: chooseClipyDatabaseFile,
            prepare: { _ = try await model.prepareClipyImport() },
            present: { model.isClipyImportPresented = true },
            isAuthorizationError: { error in
                guard case ClipyImportError.authorizationRequired = error else { return false }
                return true
            }
        )
    }

    private func chooseClipyDatabaseFile() {
        chooseDatabaseFile(
            title: "选择 Clipy sqlite.db",
            directoryURL: model.clipyDatabaseURL?.deletingLastPathComponent(),
            prepare: { _ = try await model.prepareClipyImport(from: $0) },
            present: { model.isClipyImportPresented = true }
        )
    }

    private func chooseMaccyDatabaseFile() {
        chooseDatabaseFile(
            title: "选择 Maccy Storage.sqlite",
            directoryURL: model.maccyDatabaseURL?.deletingLastPathComponent(),
            prepare: { _ = try await model.prepareMaccyImport(from: $0) },
            present: { model.isMaccyImportPresented = true }
        )
    }

    private func chooseDatabaseFile(
        title: String,
        directoryURL: URL?,
        prepare: @escaping @MainActor (URL) async throws -> Void,
        present: @escaping @MainActor () -> Void
    ) {
        let panel = makeImportOpenPanel(
            title: title,
            prompt: "选择",
            directoryURL: directoryURL
        )
        panel.begin { response in
            guard response == .OK, let url = panel.url else { return }
            Task { @MainActor in
                if (try? await prepare(url)) != nil {
                    present()
                }
            }
        }
    }

    private func chooseClipySnippetsFile() {
        let panel = makeImportOpenPanel(
            title: "选择 Clipy snippets.xml",
            prompt: "导入",
            allowedContentTypes: [.xml]
        )
        panel.begin { [model] response in
            guard response == .OK, let url = panel.url else { return }
            _ = try? model.importClipySnippetsXML(from: url)
        }
    }
}

private extension View {
    func externalImportAlert(
        title: String,
        isPresented: Binding<Bool>,
        prompt: String?,
        cancel: @escaping () -> Void,
        confirm: @escaping () -> Void
    ) -> some View {
        alert(title, isPresented: isPresented) {
            Button("取消", role: .cancel, action: cancel)
            Button("开始导入", action: confirm)
        } message: {
            Text(prompt ?? "")
        }
    }
}

private struct MonospacedPathText: View {
    private let path: String

    init(_ path: String) {
        self.path = path
    }

    var body: some View {
        Text(path)
            .font(.system(.callout, design: .monospaced))
            .lineLimit(1)
            .truncationMode(.middle)
            .textSelection(.enabled)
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
