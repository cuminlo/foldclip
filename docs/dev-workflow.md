# 开发与构建工作流

本文档补充 `AGENTS.md` 中的低频分支流程，仅在改动依赖锁、生成 FFI 绑定、检查基准测试或获取 macOS 产物时查阅。

## 1. Lockfile 同步（修改 `Cargo.toml` 后）

在 `Cargo.toml` 中添加或更新 Rust 依赖后，在 GitHub Actions 上重新生成 `core/Cargo.lock`：

```bash
gh workflow run update-lockfile.yml --ref <branch>
```

由于 `GITHUB_TOKEN` 推送不会触发 `pull_request` 的 CI 运行，拉取更新后的 `Cargo.lock` 如需立即触发 CI 验证，请手动执行：

```bash
gh workflow run ci.yml --ref <branch>
```

## 2. 性能与内存基准

性能基准（无变更 Reconcile 耗时与查询 RSS 护栏）位于 `core/foldclip-core/tests/benchmarks.rs`，随 GitHub Actions `rust-test` job 运行并以 `--nocapture` 打印实测数据。

**macOS 性能基线**：`apps/macos/Tests/FoldclipPerformanceTests` 在 release 配置下经公开 `FoldclipStore` / `PanelNavigationState` / `FloatingPanelController` seam 使用 `XCTClockMetric` 与 `XCTMemoryMetric` 测量面板打开、搜索、复制写入延迟以及冷启动/10 分钟空闲 RSS；测量默认跳过，设置 `FOLDCLIP_PERF_RUN_XCTEST=1` 启用。CI 仅在手动触发并勾选 `run_performance` 时以默认 600 秒空闲窗口运行该步骤并在日志输出测量值；普通 PR 不运行。`FoldclipCoreBridge` 中的 `PerfSignposts` 提供 `PanelOpen`、`Search`、`Capture` 三个 `os_signpost` 区间（subsystem `com.foldclip.app`，category `Performance`）。`FoldclipPerformanceSupport` 暴露同一组 fixture 的命令行入口 `FoldclipPerf`，供本机生成基线与回归检查；`macos-build` job 手动触发时打印实测指标，不设门槛。

- `scripts/perf-check.sh`：以 release 配置按场景启动独立 `FoldclipPerf` 进程（`ui` 5 次取最小值，`coldStart`、`idle` 各 1 次）并对标 `perf/baseline.json`，任一指标超过基线 ×1.2 时以非零退出码失败。默认空闲窗口取基线中的 `idleWindowSeconds`（600 秒）。
- `scripts/perf-check.sh --measure-only --idle-seconds 5`：只打印测量报告（较短的空闲窗口用于快速检查）。
- `scripts/perf-check.sh --update-baseline`：在本机运行完整 600 秒空闲窗口并原子重写 `perf/baseline.json`，不得手工填数；基线生成不允许缩短空闲窗口。延迟指标取 5 次独立 release 运行的最小值（每次运行取 300 次迭代的最小值），以抑制调度抖动。

## 3. macOS FFI 产物、SwiftPM 构建与 `.app` 打包

- `foldclip-ffi` `aarch64-apple-darwin` 静态库（`FoldclipFFI.xcframework`）、Swift 绑定与 `Foldclip.app` 由 GitHub Actions `macos-build` job 构建，分别产出 `macos-ffi-arm64` 与 `macos-app-arm64` 两个 CI Artifact；Release 工作流也会为每个 `v<version>` 发布附带 `FoldclipFFI.xcframework.zip` 及其 `.sha256`。
- `macos-build` job 按 `core/foldclip-core/src/**`、`core/foldclip-core/Cargo.toml`、`core/foldclip-ffi/src/**`、`core/foldclip-ffi/Cargo.toml`、`core/foldclip-ffi/uniffi-bindgen.rs`、`core/Cargo.toml`、`core/Cargo.lock`、`scripts/build-macos-xcframework.sh` 与 rustc/Xcode 版本精确缓存 `FoldclipFFI.xcframework` 及已安装的 Swift bindings（排除 `tests/**`）；命中时跳过 `build-macos-xcframework.sh`。缓存键不做前缀恢复，避免旧 FFI 被当成新产物测试。SwiftPM `.build` 目前只报告体积与构建/测试分段耗时，未缓存。
- CI 与 Release 工作流先运行 `scripts/import-macos-signing-identity.sh`，把仓库 Secrets `MACOS_SIGNING_CERT_P12`（base64 编码的 `.p12`）与 `MACOS_SIGNING_CERT_PASSWORD` 导入临时钥匙串，再以 `CODESIGN_IDENTITY` 传给 `scripts/bundle-macos-app.sh`，用固定的自签名证书签名（见 [ADR 0009](adr/0009-stable-self-signed-macos-identity.md)），job 结束时删除钥匙串；fork PR 没有 Secrets 时 CI 回退为 ad-hoc 签名。本地打包不设置 `CODESIGN_IDENTITY`，保持 ad-hoc 签名。更新证书：`base64 -i foldclip-signing.p12 | pbcopy`，然后 `gh secret set MACOS_SIGNING_CERT_P12 --repo cuminlo/foldclip` 与 `gh secret set MACOS_SIGNING_CERT_PASSWORD --repo cuminlo/foldclip`；注意更换证书会改变指定需求（certificate leaf），所有用户需要重新授权一次辅助功能。
- 本地开发无需编译 Rust，先拉取预编译产物，即可直接执行 SwiftPM 测试与 `.app` 打包：
  ```bash
  scripts/fetch-macos-ffi.sh --release v0.1.0 # 从公开 GitHub Release 下载并按 .sha256 校验（无需 gh 认证、不过期）
  scripts/fetch-macos-ffi.sh          # 默认拉取当前分支最新成功 CI 的 macos-ffi-arm64；main 上取最近合并 PR 的 CI（需 gh 认证）
  swift test --package-path apps/macos -Xswiftc -warnings-as-errors # 一并编译 FoldclipCoreBridge / FoldclipApp 并运行全部测试
  scripts/bundle-macos-app.sh         # 输出到 apps/macos/dist/Foldclip.app（已 gitignore）
  ```
- **应用图标**：母版为 `assets/icon/FoldclipIcon.svg`，生成的 `apps/macos/Resources/AppIcon.icns` 入库；修改母版后运行 `scripts/build-macos-app-icon.sh` 重新生成（仅依赖 macOS 自带 `sips` 与 `iconutil`），`scripts/bundle-macos-app.sh` 会自动把 `.icns` 拷入 `Contents/Resources` 并写入 `CFBundleIconFile`。
- **Swift 6.4 CLT 注意事项**：直接运行 `swift test --package-path apps/macos`（不要串联 `swift build && swift test`）；若刚执行过 `swift build` 后首次 `swift test` 报 `TestingMacros` 插件未找到，单独重跑一次 `swift test --package-path apps/macos` 即可。
- 若需单独为 Swift / Kotlin 生成源码绑定，使用 `scripts/gen-bindings.sh <swift|kotlin> [out-dir]`（CI 的 `ffi-bindings` job 会上传 `uniffi-bindings` 产物）。
- 如需在本地运行 `gen-bindings.sh` 或 `build-macos-xcframework.sh`，同样应使用临时 `CARGO_TARGET_DIR`，不得在本地保留 `core/target/`。
- `apps/macos/` 测试默认使用 Swift `Testing`（`import Testing`），确保仅安装 Command Line Tools（无完整 Xcode）的本机可直接运行 `swift test`；唯一例外是 `FoldclipPerformanceTests` 性能 target，它使用 `XCTest` 的 `XCTClockMetric`/`XCTMemoryMetric`（通过 `#if canImport(XCTest)` 保护，仅在完整 Xcode 环境编译并由 CI 以 `FOLDCLIP_PERF_RUN_XCTEST=1` 运行）。`scripts/perf-check.sh` 使用共享的 `FoldclipPerformanceSupport`/`FoldclipPerf` 入口，在两种环境均以 release 配置运行。
- `apps/macos/Package.swift` 保持 `// swift-tools-version: 5.10`（勿升至 `6.0`，否则本机 Swift 6.4 CLT 无法加载 `TestingMacros` 插件，且 UniFFI 生成代码需在 Swift 5 语言模式下编译）。

## 4. Homebrew 发布与安装（Tap 仓库）

Foldclip 通过个人 Tap 仓库 [`cuminlo/homebrew-tap`](https://github.com/cuminlo/homebrew-tap) 分发 Apple Silicon（`arm64`）版 `Foldclip.app`（Homebrew Cask）。

- **安装与升级**：
  ```bash
  brew install --cask cuminlo/tap/foldclip
  brew upgrade --cask foldclip
  ```
- **发版步骤**：
  1. 更新 [`core/Cargo.toml`](../core/Cargo.toml) 中的 `version`（如需更新依赖锁，同步执行第 1 节）；
  2. 提交并推送与 `core/Cargo.toml` 版本一致的 SemVer tag（如 `git tag v0.1.0 && git push origin v0.1.0`）；
  3. GitHub Actions [`.github/workflows/release.yml`](../.github/workflows/release.yml) 会自动校验版本、构建 `Foldclip.app` 与 FFI XCFramework，向 `cuminlo/foldclip` 的 GitHub Release 上传 `Foldclip-<version>-arm64.zip`、`FoldclipFFI.xcframework.zip` 与 `FoldclipFFI.xcframework.zip.sha256`，并用 `scripts/render-homebrew-cask.sh` 更新 `cuminlo/homebrew-tap` 的 `Casks/foldclip.rb`（cask 默认指向 `cuminlo/foldclip` 的 `v<version>` Release、`arm64` 与 macOS ≥ Sonoma）。
- **Token 权限要求**：
  - 发布流程依赖 `cuminlo/foldclip` 仓库 Actions Secret `HOMEBREW_TAP_TOKEN`（Fine-grained PAT，Repository access 仅需授权 `cuminlo/homebrew-tap`，Permissions 仅需 `Contents: Read and write`），仅用于提交 Tap cask；GitHub Release 资产由工作流内置 `GITHUB_TOKEN`（`contents: write`）上传。
  - 签名依赖同一仓库的 Actions Secrets `MACOS_SIGNING_CERT_P12` 与 `MACOS_SIGNING_CERT_PASSWORD`（见第 3 节），Release 工作流缺少任一项会直接失败。
- **Cask 校验**：校验配方 DSL 合法性需对已 tap 名称执行只读 `brew audit --cask --strict cuminlo/tap/foldclip`（Homebrew 7+ 禁止直接对本地 `.rb` 文件路径运行 `brew audit`）。
- **公开 Release 的 FFI 产物**：
  - 贡献者可用 `scripts/fetch-macos-ffi.sh --release v0.1.0` 从公开 GitHub Release 下载 `FoldclipFFI.xcframework.zip`、校验其 sha256 并解压到 `apps/macos/Vendor`，无需 `gh` 认证，也不会过期。

## 5. 本地 Git 钩子（可选）

仓库在 `.githooks/pre-commit` 提供提交前检查：拒绝本地残留 `core/target/`、对暂存的 `*.rs` 执行 `rustfmt --edition 2021 --check`，并禁止在 `sidecar.rs` 之外用 `format!()` 拼接 `.meta.toml` 路径（应使用 `sidecar_path_for()`）。在克隆中启用：

```bash
git config core.hooksPath .githooks
```
