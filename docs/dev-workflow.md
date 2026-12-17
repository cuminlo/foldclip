# 开发与构建工作流

本文档补充 `AGENTS.md` 中的低频分支流程，仅在改动依赖锁、生成 FFI 绑定、检查基准测试或获取 Android/macOS 产物时查阅。

## 1. Lockfile 同步（修改 `Cargo.toml` 后）

在 `Cargo.toml` 中添加或更新 Rust 依赖后，在 GitHub Actions 上重新生成 `core/Cargo.lock`：

```bash
gh workflow run update-lockfile.yml --ref <branch>
```

由于 `GITHUB_TOKEN` 推送不会触发 `on: push` CI 运行，拉取更新后的 `Cargo.lock` 如需立即触发 CI 验证，请手动执行：

```bash
gh workflow run ci.yml --ref <branch>
```

## 2. 性能与内存预算基准

预算基准（1000 文件无变更 Reconcile < 50 ms、查询 RSS < 200 MB）位于 `core/foldclip-core/tests/benchmarks.rs`，随 GitHub Actions `rust-test` job 运行并以 `--nocapture` 打印实测数据。

## 3. macOS FFI 产物、SwiftPM 构建与 `.app` 打包

- `foldclip-ffi` `aarch64-apple-darwin` 静态库（`FoldclipFFI.xcframework`）、Swift 绑定与 ad-hoc 签名的 `Foldclip.app` 由 GitHub Actions `macos-build` job 构建，分别产出 `macos-ffi-arm64` 与 `macos-app-arm64` 两个 CI Artifact；Release 工作流也会为每个 `v<version>` 发布附带 `FoldclipFFI.xcframework.zip` 及其 `.sha256`。
- 本地开发无需编译 Rust，先拉取预编译产物，即可直接执行 SwiftPM 测试与 `.app` 打包：
  ```bash
  scripts/fetch-macos-ffi.sh --release v0.1.0 # 从公开 GitHub Release 下载并按 .sha256 校验（无需 gh 认证、不过期）
  scripts/fetch-macos-ffi.sh          # 默认拉取当前分支（或回退 main）最新成功 CI 的 macos-ffi-arm64（需 gh 认证）
  swift test --package-path apps/macos -Xswiftc -warnings-as-errors # 一并编译 FoldclipCoreBridge / FoldclipApp 并运行全部测试
  scripts/bundle-macos-app.sh         # 输出到 apps/macos/dist/Foldclip.app（已 gitignore）
  ```
- **应用图标**：母版为 `assets/icon/FoldclipIcon.svg`，生成的 `apps/macos/Resources/AppIcon.icns` 入库；修改母版后运行 `scripts/build-macos-app-icon.sh` 重新生成（仅依赖 macOS 自带 `sips` 与 `iconutil`），`scripts/bundle-macos-app.sh` 会自动把 `.icns` 拷入 `Contents/Resources` 并写入 `CFBundleIconFile`。
- **Swift 6.4 CLT 注意事项**：直接运行 `swift test --package-path apps/macos`（不要串联 `swift build && swift test`）；若刚执行过 `swift build` 后首次 `swift test` 报 `TestingMacros` 插件未找到，单独重跑一次 `swift test --package-path apps/macos` 即可。
- 若需单独为 Swift / Kotlin 生成源码绑定，使用 `scripts/gen-bindings.sh <swift|kotlin> [out-dir]`（CI 的 `ffi-bindings` job 会上传 `uniffi-bindings` 产物）。
- 如需在本地运行 `gen-bindings.sh` 或 `build-macos-xcframework.sh`，同样应使用临时 `CARGO_TARGET_DIR`，不得在本地保留 `core/target/`。
- `apps/macos/` 测试统一使用 Swift `Testing`（`import Testing`），不使用 `XCTest`，确保仅安装 Command Line Tools（无完整 Xcode）的本机可直接运行 `swift test`。
- `apps/macos/Package.swift` 保持 `// swift-tools-version: 5.10`（勿升至 `6.0`，否则本机 Swift 6.4 CLT 无法加载 `TestingMacros` 插件，且 UniFFI 生成代码需在 Swift 5 语言模式下编译）。

## 4. Android 云端构建与真机测试

完整的 Android 构建（`cargo-ndk` 编译 `arm64-v8a` `.so` + `uniffi-bindgen` + `./gradlew assembleDebug`）在 GitHub Actions 上运行并上传 APK 产物。不要在本地安装 Android Studio、NDK、Gradle 或模拟器；通过 `gh run download` 下载产物并配合 `adb install -r` 在真机上测试。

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
- **公开 Release 的 FFI 产物**：
  - 贡献者可用 `scripts/fetch-macos-ffi.sh --release v0.1.0` 从公开 GitHub Release 下载 `FoldclipFFI.xcframework.zip`、校验其 sha256 并解压到 `apps/macos/Vendor`，无需 `gh` 认证，也不会过期。
