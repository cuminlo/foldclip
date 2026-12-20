# AGENTS.md

## 项目概览

Foldclip 是一个跨平台的原生剪贴板与片段管理器（**macOS** 与 **Android** 均已实现），围绕**文件夹即数据库**（Folder-as-Database）模型构建。

- **共享核心**：Rust（`core/`：`foldclip-core`、`foldclip-ffi`、`foldclip-cli`），使用 Mozilla UniFFI 绑定
- **macOS 客户端**：原生 Swift / SwiftUI / AppKit（`apps/macos/`）
- **Android 客户端**：原生 Kotlin / Jetpack Compose（`apps/android/`，仅构建 `arm64-v8a`）

## 架构不变量

1. **业务逻辑仅存在于核心**：文件命名、去重、frontmatter 解析、搜索排序、文件监听、GC 与**对账**（Reconcile）100% 位于 `foldclip-core` 中。原生 UI 绝不能直接扫描或解析**同步文件夹**（Sync Folder），也不得自行实现搜索。
2. **同步文件夹必须纯净**：**本机缓存**（Local Cache，包括 `index.db`、WAL/SHM 文件、缓存缩略图）与设备本地偏好（快捷键、应用黑名单、窗口位置）绝不能写入**同步文件夹**。
3. **单向事件流**：所有变更（本地剪贴板捕获、UI 编辑或外部文件变更）都经过 `foldclip-core` 流转，由它更新磁盘与**本机缓存**，并通过 `CoreEventListener` 通知 UI。

## 性能与内存预算

- **定性目标**：保持常驻轻量与受控的内存峰值，不设写死的数值承诺；通过下文的惰性加载、索引截断、缩略图与内存回收约束控制占用。
- **强制约束**：
  1. 列表查询只返回轻量摘要（`preview_text`）；完整文本载荷与原始图片按需惰性加载。
  2. 超过 2 MB 的文本**剪贴条目**（Clip）会完整保存到磁盘，但 FTS5 只索引前 64 KB。
  3. 列表只渲染降采样后的磁盘缓存缩略图；完整图片仅在显式预览时解码，并在面板关闭时释放。
  4. 文件监听器（File Watcher）使用 300 ms 滑动窗口对突发变更做防抖，并在单个 SQLite 事务中批量更新**本机缓存**。
  5. 客户端处于非活跃状态时，若隐藏超过 15 秒或收到 `onTrimMemory`，会裁剪图片缓存并执行 `PRAGMA shrink_memory`。

## 构建与 CI 流程（节省本地磁盘）

1. **CI 优先与本地轻量检查**：所有完整编译、测试、`clippy` 与基准测试都在 GitHub Actions 上运行（`.github/workflows/ci.yml`）。**不要**在本地运行 `cargo build`、`cargo test` 或 `cargo clippy`，也**不要**在本地保留 `core/target/`。提交前在本地运行 `rustfmt --edition 2021 <files>` 格式化，推送前运行 `scripts/check-rust.sh` 在临时目录做一次类型检查。
2. **Git 分支与 CI 检查**：CI 仅在面向 `main` 的 `pull_request` 上自动触发；PR 的 `pull_request` 运行已经验证合并结果，合并到 `main` 后不再重复运行。功能分支推送需打开或更新 PR 后才会运行 CI；未关联 PR 或需要手动验证时可用 `gh workflow run ci.yml --ref <branch>` 手动触发。通过 `scripts/ci-failure.sh [run-id]` 等待当前 `HEAD` 结果与各 Job 摘要（不要手写 `gh run list --limit 1` 或 `gh run watch`，以免拿到上一次运行）。合并到 `main` 以及关闭 GitHub Issues 需用户明确确认。
3. **按需查阅构建细节**：改动 `Cargo.toml` 依赖锁、生成 Swift / Kotlin FFI 绑定、查看预算基准位置，或获取/验证 macOS 产物时，见 [`docs/dev-workflow.md`](docs/dev-workflow.md)。

## 关键文档

- 领域词汇：[`GLOSSARY.md`](GLOSSARY.md)
- 审查与判断标准：[`CODING_STANDARDS.md`](CODING_STANDARDS.md)
- 架构决策：[`docs/adr/`](docs/adr/)
- 核心模块导航：[`docs/core-architecture.md`](docs/core-architecture.md)
- 磁盘布局与同步安全：[`docs/storage-protocol.md`](docs/storage-protocol.md)
- UX 与平台规范：[`docs/product-spec.md`](docs/product-spec.md)
- Android 界面规范：[`docs/android-ui.md`](docs/android-ui.md)
- 开发与构建工作流：[`docs/dev-workflow.md`](docs/dev-workflow.md)

## Agent 技能

### Issue 跟踪

本仓库的 Issues 与规格通过 GitHub Issues（`cuminlo/foldclip`）跟踪。参见 `docs/agents/issue-tracker.md`。

### 分诊标签

使用五个默认分诊标签（`needs-triage`、`needs-info`、`ready-for-agent`、`ready-for-human`、`wontfix`）。参见 `docs/agents/triage-labels.md`。

### 领域文档

单上下文布局（`GLOSSARY.md` 与 `docs/adr/` 位于仓库根目录）。参见 `docs/agents/domain.md`。
