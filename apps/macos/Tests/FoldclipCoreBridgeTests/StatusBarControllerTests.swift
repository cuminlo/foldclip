import AppKit
import Foundation
import Testing
import FoldclipCoreBridge

@MainActor
@Suite("StatusBarController")
struct StatusBarControllerTests {
    private func makePreferences() -> (preferences: LocalPreferencesStore, defaultsSuite: String) {
        let suite = TestFixtures.makeUserDefaults()
        return (LocalPreferencesStore(defaults: suite.defaults), suite.suiteName)
    }

    private func cleanUp(suiteName: String) {
        UserDefaults(suiteName: suiteName)?.removePersistentDomain(forName: suiteName)
    }

    @Test("Menu uses unified '设置…' wording, restrained SF Symbols template icons, and clear separators")
    func menuItemsAndIcons() {
        let (preferences, suiteName) = makePreferences()
        defer { cleanUp(suiteName: suiteName) }

        var triggeredSettings = 0
        let controller = StatusBarController(
            preferences: preferences,
            store: nil,
            actions: StatusBarController.Actions(openPreferences: { triggeredSettings += 1 })
        )
        let menu = NSMenu()
        controller.menuNeedsUpdate(menu)

        let titles = menu.items.map { $0.isSeparatorItem ? "---" : $0.title }
        #expect(titles == [
            "打开剪贴板历史",
            "打开片段列表",
            "---",
            "暂停录制",
            "清空历史…",
            "---",
            "管理片段…",
            "立即对账",
            "---",
            "设置…",
            "---",
            "退出 Foldclip"
        ])
        #expect(!menu.items.contains { $0.title == "偏好设置…" })

        let expectedTemplatedTitles: Set<String> = [
            "打开剪贴板历史",
            "打开片段列表",
            "暂停录制",
            "清空历史…",
            "管理片段…",
            "立即对账",
            "设置…"
        ]
        for item in menu.items where expectedTemplatedTitles.contains(item.title) {
            #expect(item.image != nil, "Expected SF Symbol icon for \(item.title)")
            #expect(item.image?.isTemplate == true, "Expected template icon for \(item.title)")
        }

        let quitItem = menu.items.first { $0.title == "退出 Foldclip" }
        #expect(quitItem?.image == nil)
        #expect(quitItem?.keyEquivalent == "q")

        let settingsItem = menu.items.first { $0.title == "设置…" }
        #expect(settingsItem?.keyEquivalent == ",")
        #expect(settingsItem?.keyEquivalentModifierMask == .command)
        if let settingsItem, let action = settingsItem.action {
            _ = settingsItem.target?.perform(action, with: settingsItem)
        }
        #expect(triggeredSettings == 1)
    }

    @Test("Paused recording switches menu label and template icon; status bar icon rendering remains intact")
    func pausedStateAndStatusIcon() {
        let (preferences, suiteName) = makePreferences()
        defer { cleanUp(suiteName: suiteName) }

        preferences.update { $0.recordingPaused = true }
        let controller = StatusBarController(preferences: preferences, store: nil)
        let menu = NSMenu()
        controller.menuNeedsUpdate(menu)

        let resumeItem = menu.items.first { $0.title == "恢复录制" }
        #expect(resumeItem != nil)
        #expect(resumeItem?.image?.isTemplate == true)

        let normalIcon = StatusBarController.iconImage(for: StatusBarController.IconState())
        let pausedIcon = StatusBarController.iconImage(for: StatusBarController.IconState(isRecordingPaused: true))
        let conflictIcon = StatusBarController.iconImage(for: StatusBarController.IconState(hasSyncConflict: true))
        #expect(normalIcon.size == StatusBarController.iconSize)
        #expect(pausedIcon.size == StatusBarController.iconSize)
        #expect(conflictIcon.size == StatusBarController.iconSize)
        #expect(normalIcon.isTemplate)
        #expect(pausedIcon.isTemplate)
        #expect(conflictIcon.isTemplate)
    }

    @Test("Sync conflicts appear in their own menu section and trigger manager/dismiss callbacks")
    func syncConflictsSection() async throws {
        let (preferences, suiteName) = makePreferences()
        defer { cleanUp(suiteName: suiteName) }
        let root = try TestFixtures.makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(at: root) }

        let sync = root.appendingPathComponent("sync", isDirectory: true)
        let cache = root.appendingPathComponent("cache", isDirectory: true)
        preferences.setCustomSyncFolderPath(sync.path)
        let store = try FoldclipStore(preferencesStore: preferences, cacheDirectory: cache)
        defer { store.shutdown() }

        let group = try store.createSnippetGroup(CreateSnippetGroupRequest(name: "Work", order: nil, enabled: true))
        let conflictFile = sync
            .appendingPathComponent("snippets", isDirectory: true)
            .appendingPathComponent(group.dirName, isDirectory: true)
            .appendingPathComponent("note.sync-conflict-20260101-120000-ABC.md")
        try Data("---\ntitle: Conflict\n---\nbody\n".utf8).write(to: conflictFile)
        for _ in 0..<200 where store.snippetConflicts.isEmpty {
            try await Task.sleep(for: .milliseconds(10))
        }
        #expect(!store.snippetConflicts.isEmpty)

        var openedManager = 0
        var dismissed = 0
        let controller = StatusBarController(
            preferences: preferences,
            store: store,
            actions: StatusBarController.Actions(
                openSnippetManager: { openedManager += 1 },
                dismissConflicts: { dismissed += 1 }
            )
        )
        let menu = NSMenu()
        controller.menuNeedsUpdate(menu)

        let conflictItem = try #require(menu.items.first { $0.title.hasPrefix("同步冲突（") })
        let dismissItem = try #require(menu.items.first { $0.title == "忽略冲突提示" })
        #expect(conflictItem.image?.isTemplate == true)
        #expect(dismissItem.image?.isTemplate == true)

        if let action = conflictItem.action {
            _ = conflictItem.target?.perform(action, with: conflictItem)
        }
        if let action = dismissItem.action {
            _ = dismissItem.target?.perform(action, with: dismissItem)
        }
        #expect(openedManager == 1)
        #expect(dismissed == 1)
    }
}
