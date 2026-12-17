# Rust 共享核心与 UniFFI 原生绑定

Status: Accepted

所有业务逻辑（目录协议解析、去重、全文与模糊搜索、文件监听、自动清理与 **Reconcile**）100% 收口在 Rust 共享核心库中，通过 Mozilla UniFFI 向 macOS 原生 Swift（SwiftUI/AppKit）与规划中的 Android 原生 Kotlin（Jetpack Compose）暴露类型安全接口。

## Considered Options

- **Electron / Tauri / Flutter 等跨端 UI 框架**：桌面端非抢焦点悬浮面板、全屏覆盖与系统菜单栏集成手感欠佳，或常驻内存难以严控。
- **Swift 与 Kotlin 各自独立实现核心逻辑**：两套文件解析、搜索排序和清理策略极易产生行为漂移，跨端同步时容易互相冲突或误删数据。

## Consequences

- macOS 与规划中的 Android 均保留纯粹的系统级原生交互能力与极低内存占用。
- 各客户端 UI 层保持薄层状态，严禁自行扫描解析 **Sync Folder** 或重复实现搜索逻辑，一切状态变更以 Rust 核心的事件回调为准。
