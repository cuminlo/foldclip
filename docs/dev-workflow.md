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

## 3. macOS FFI 产物与 UniFFI 绑定生成

- `foldclip-ffi` 二进制文件与 macOS Swift 绑定在 GitHub Actions 上构建；本地开发仅使用轻量预构建产物，或下载 CI 构建的 `.app`。
- Swift / Kotlin 绑定源码由 `scripts/gen-bindings.sh <swift|kotlin> [out-dir]` 从编译好的 cdylib 生成（CI 的 `ffi-bindings` job 会生成两种绑定并上传 `uniffi-bindings` 产物）。
- 如需在本地生成绑定，同样必须使用临时 `CARGO_TARGET_DIR`，不得在本地保留 `core/target/`。

## 4. Android 云端构建与真机测试

完整的 Android 构建（`cargo-ndk` 编译 `arm64-v8a` `.so` + `uniffi-bindgen` + `./gradlew assembleDebug`）在 GitHub Actions 上运行并上传 APK 产物。不要在本地安装 Android Studio、NDK、Gradle 或模拟器；通过 `gh run download` 下载产物并配合 `adb install -r` 在真机上测试。
