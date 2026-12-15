# AGENTS.md

## 项目概览

Foldclip 是一个跨平台的原生剪贴板与片段管理器（**macOS** + **Android**），围绕**文件夹即数据库**（Folder-as-Database）模型构建。

- **共享核心**：Rust（`core/`：`foldclip-core`、`foldclip-ffi`、`foldclip-cli`），使用 Mozilla UniFFI 绑定
- **macOS 客户端**：原生 Swift / SwiftUI / AppKit（`apps/macos/`）
- **Android 客户端**：原生 Kotlin / Jetpack Compose（`apps/android/`）

## 架构不变量

1. **业务逻辑仅存在于核心**：文件命名、去重、frontmatter 解析、搜索排序、文件监听、GC 与**对账**（Reconcile）100% 位于 `foldclip-core` 中。原生 UI 绝不能直接扫描或解析**同步文件夹**（Sync Folder），也不得自行实现搜索。
2. **同步文件夹必须纯净**：**本机缓存**（Local Cache，包括 `index.db`、WAL/SHM 文件、缓存缩略图）与设备本地偏好（快捷键、应用黑名单、窗口位置）绝不能写入**同步文件夹**。
3. **单向事件流**：所有变更（本地剪贴板捕获、UI 编辑或外部文件变更）都经过 `foldclip-core` 流转，由它更新磁盘与**本机缓存**，并通过 `CoreEventListener` 通知 UI。

## 性能与内存预算（< 200 MB）

- **目标占用**：空闲 40–80 MB，峰值 ≤ 150 MB（硬上限：200 MB）。
- **强制约束**：
  1. 列表查询只返回轻量摘要（`preview_text`）；完整文本载荷与原始图片按需惰性加载。
  2. 超过 2 MB 的文本**剪贴条目**（Clip）会完整保存到磁盘，但 FTS5 只索引前 64 KB。
  3. 列表只渲染降采样后的磁盘缓存缩略图；完整图片仅在显式预览时解码，并在面板关闭时释放。
  4. 文件监听器（File Watcher）使用 300 ms 滑动窗口对突发变更做防抖，并在单个 SQLite 事务中批量更新**本机缓存**。
  5. 客户端处于非活跃状态时，若隐藏超过 15 秒或收到 `onTrimMemory`，会裁剪图片缓存并执行 `PRAGMA shrink_memory`。

## 构建与 CI 流程（节省本地磁盘）

1. **CI 优先的 Rust 流程**：所有 Rust 编译、测试、`clippy` 与基准测试都在 GitHub Actions 上运行（`.github/workflows/ci.yml`）。**不要**在本地运行 `cargo build`、`cargo test` 或 `cargo clippy`，也**不要**在本地保留 `core/target/`。提交前在本地运行 `rustfmt --edition 2021 <files>` 是允许且推荐的，因为它不会编译或生成 `core/target/`。允许在推送前做一次临时类型检查：`tmp=$(mktemp -d); (cd core && CARGO_TARGET_DIR="$tmp" cargo check --locked --workspace --all-targets); rm -rf "$tmp"`（之后请删除该临时 target 目录）。预算基准（1000 文件无变更 Reconcile < 50 ms、查询 RSS < 200 MB）位于 `core/foldclip-core/tests/benchmarks.rs`，随 `rust-test` job 运行并以 `--nocapture` 打印实测数据。
2. **Lockfile 同步**：在 `Cargo.toml` 中添加或更新 Rust 依赖后，运行 `gh workflow run update-lockfile.yml --ref <branch>` 在 GitHub Actions 上重新生成 `core/Cargo.lock`。由于 `GITHUB_TOKEN` 推送不会触发 `on: push` CI 运行，如需立即进行 CI 验证，请在拉取后运行 `gh workflow run ci.yml --ref <branch>`。
3. **Android 云端构建**：完整的 Android 构建（`cargo-ndk` 编译 `arm64-v8a` `.so` + `uniffi-bindgen` + `./gradlew assembleDebug`）在 GitHub Actions 上运行并上传 APK 产物。不要在本地安装 Android Studio、NDK、Gradle 或模拟器；通过 `gh run download` + `adb install -r` 在真机上测试。
4. **macOS FFI 产物**：`foldclip-ffi` 二进制文件与 macOS Swift 绑定在 GitHub Actions 上构建。本地开发仅使用轻量预构建产物，或下载 CI 构建的 `.app`。Swift / Kotlin 绑定源码由 `scripts/gen-bindings.sh <swift|kotlin> [out-dir]` 从编译好的 cdylib 生成（CI 的 `ffi-bindings` job 会生成两种绑定并上传 `uniffi-bindings` 产物）；本地运行同样使用临时 `CARGO_TARGET_DIR`，不要在本地保留 `core/target/`。
5. **Git 分支与推送约定**：功能分支可以直接推送（`git push`）以触发 CI，并通过 `scripts/ci-failure.sh` 检查结果。合并到 `main` 以及关闭 GitHub Issues 仍需用户明确确认。
6. **CI 结果与失败摘录**：运行 `scripts/ci-failure.sh [run-id]`；无参数时按当前 `HEAD` 的 SHA 等待对应运行，并输出简洁的结果或失败摘录，而不是原始日志。不要手写 `gh run list --limit 1` 或 `gh run watch`，以免拿到上一次运行。

## 关键文档

- 领域词汇：[`GLOSSARY.md`](GLOSSARY.md)
- 审查与判断标准：[`CODING_STANDARDS.md`](CODING_STANDARDS.md)
- 架构决策：[`docs/adr/`](docs/adr/)
- 核心模块导航：[`docs/core-architecture.md`](docs/core-architecture.md)
- 磁盘布局与同步安全：[`docs/storage-protocol.md`](docs/storage-protocol.md)
- UX 与平台规范：[`docs/product-spec.md`](docs/product-spec.md)

## Agent 技能

### Issue 跟踪

本仓库的 Issues 与规格通过 GitHub Issues（`cuminlo/foldclip`）跟踪。参见 `docs/agents/issue-tracker.md`。

### 分诊标签

使用五个默认分诊标签（`needs-triage`、`needs-info`、`ready-for-agent`、`ready-for-human`、`wontfix`）。参见 `docs/agents/triage-labels.md`。

### 领域文档

单上下文布局（`GLOSSARY.md` 与 `docs/adr/` 位于仓库根目录）。参见 `docs/agents/domain.md`。
