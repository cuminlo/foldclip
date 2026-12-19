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

## 4. Android 云端构建、固定签名与真机验证

Android 客户端仅构建 `arm64-v8a`（`minSdk = 30`、`compileSdk = targetSdk = 36`），本地开发不要求安装 Android SDK/NDK 或编译 Rust：Kotlin 绑定与 `libfoldclip_ffi.so` 由 GitHub Actions `ci.yml` 的 `android-build` job 经 `cargo-ndk` 与 `scripts/gen-bindings.sh` 生成并精确缓存（缓存键绑定源码与工具链版本，不使用前缀恢复）。

- **CI 构建与产物**：`android-build` 运行 `./gradlew --no-daemon testDebugUnitTest assembleDebug`，并上传 `android-apk-arm64` Artifact（`app-debug.apk`，保留 14 天）；`shell-lint` job 对 `scripts/*.sh` 执行 `bash -n` 与 `shellcheck`。PR CI 在缺少 Android Secrets 时回退为 debug keystore 签名（仅限 CI 调试产物）；Release 构建绝不回退。
- **下载并安装到真机**（需要已启用 USB 调试的 arm64 真机与 `gh` 登录）：
  ```bash
  scripts/ci-failure.sh            # 等待当前分支 HEAD 的 CI；失败时打印精简日志摘录
  scripts/ci-failure.sh --wait-all # 可选：等待所有 job 结束后再汇总失败日志（无需等待时可跳过）
  gh run download <run-id> --name android-apk-arm64 --dir build/android-apk
  adb install -r build/android-apk/app-debug.apk
  ```
  其中 `<run-id>` 可取自 `gh run list --workflow ci.yml`，或 `scripts/ci-failure.sh` 成功时输出的 `CI run <run-id>: success`。也可以直接运行 `scripts/android-device-smoke.sh --run-id <run-id>`（或 `--apk build/android-apk/app-debug.apk`）自动下载、校验同名 `.sha256`（若存在）、`adb install -r`、启动应用并打印真机检查清单；`--skip-install` 只打印清单。
- **固定签名 Secrets**：仓库级 Actions Secrets 为 `ANDROID_KEYSTORE_BASE64`（base64 编码的 release keystore）、`ANDROID_KEYSTORE_PASSWORD`、`ANDROID_KEY_ALIAS`、`ANDROID_KEY_PASSWORD`。配置示例：`base64 < foldclip-release.jks | gh secret set ANDROID_KEYSTORE_BASE64 --repo cuminlo/foldclip`，再分别设置其余三个 Secrets。CI 仅在四项齐全时使用固定 keystore；**Release 工作流缺少任一项会明确失败，不会回退 debug 或未签名 APK**，Gradle 的 release 任务在缺少签名环境变量时也会显式报错。
- **Release APK 与校验文件**：推送 `v<version>` tag 触发 [`.github/workflows/release.yml`](../.github/workflows/release.yml)。`release-macos` 完成后，`release-android` job 会再次校验 tag 与 `core/Cargo.toml` 版本一致，并运行 `./gradlew :app:printVersionInfo` 校验 Android Gradle 的 `versionName` 与 `versionCode`（`MAJOR*1_000_000 + MINOR*1_000 + PATCH`）；随后用 `cargo-ndk -t arm64-v8a -P 30` 构建 FFI、以 `./gradlew --no-daemon testDebugUnitTest assembleRelease` 构建固定签名的 release APK，校验 APK 签名证书、清单版本与唯一 ABI `arm64-v8a`，最后把 `Foldclip-<version>-arm64-v8a.apk` 与 `Foldclip-<version>-arm64-v8a.apk.sha256` 上传到同一 GitHub Release（与 macOS 资产并列；Job 权限 `contents: write`）。下载后可执行 `shasum -a 256 -c Foldclip-<version>-arm64-v8a.apk.sha256`（或 `sha256sum -c`）校验。当前仅发布 `arm64-v8a`，多 ABI 构建不在范围内。
- **发版 tag 流程**：更新 `core/Cargo.toml` 的 `version` 并提交；确认 CI 通过且 Android 四项签名 Secrets、macOS 签名 Secrets 与 `HOMEBREW_TAP_TOKEN` 均已配置；创建并推送与版本一致的 tag（如 `git tag v0.1.0 && git push origin v0.1.0`），或以 `gh workflow run release.yml --ref main -f tag=v0.1.0` 手动触发。版本或签名校验失败会直接中止，不产生回退构建。
- **真机冒烟清单**（使用下载的 CI APK 逐项确认；建议先跑 `scripts/ci-failure.sh` 确认流程与脚本无回归）：
  1. 首次启动授予 `MANAGE_EXTERNAL_STORAGE`，确认默认 Sync Folder `Documents/foldclip` 可初始化；拒绝权限时应用应优雅提示并可在设置中重新授权。
  2. 通道 1：切回前台后复制新文本，History 自动新增，且应用内复制不会产生重复回声；通道 2：点击下拉快捷磁贴，短暂跳转后自动返回并 Toast 提示；通道 3：从其他应用分享文本/图片至 Foldclip，可存入 History 或 Snippet。
  3. 通道 4（可选）：授予 `POST_NOTIFICATIONS` 后开启通知栏入口，通知栏出现常驻通知且文本为最新一条剪贴内容的预览，点按「复制最新」后可直接在其他应用粘贴、点按「存入历史」抓取正常、点按通知打开应用；在系统设置关闭通知后应用无崩溃并自动禁用该入口，重新开启可恢复。通道 5（可选）：启用 Shizuku 并授权后后台复制可被捕获；未运行或撤销 Shizuku 时无感回落普通模式且无崩溃。
  4. 同步对账：在外部修改 Sync Folder 文件或改动 Snippet 后切回前台，自动 `Reconcile` 刷新列表；在设置中切换到新的 Sync Folder，确认旧目录文件原封不动，新目录初始化并使用新缓存路径；Sync Folder 内不出现 Local Cache 或应用偏好文件。
  5. 内存与预览：滚动历史/片段、打开预览正常；退到后台超过 15 秒或收到系统内存回收回调后返回应用，缓存缩略图/解码位图被释放且无崩溃；列表与详情仅在可见/打开时懒加载预览，不预加载全量图片。

## 5. Homebrew 发布与安装（Tap 仓库）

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

## 6. 本地 Git 钩子（可选）

仓库在 `.githooks/pre-commit` 提供提交前检查：拒绝本地残留 `core/target/`、对暂存的 `*.rs` 执行 `rustfmt --edition 2021 --check`，并禁止在 `sidecar.rs` 之外用 `format!()` 拼接 `.meta.toml` 路径（应使用 `sidecar_path_for()`）。在克隆中启用：

```bash
git config core.hooksPath .githooks
```
