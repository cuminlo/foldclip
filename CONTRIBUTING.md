# Contributing to Foldclip

Thanks for your interest in Foldclip! Bug reports, documentation fixes, design feedback, and code contributions are all welcome.

By participating in this project, you agree to follow the [Code of Conduct](CODE_OF_CONDUCT.md). For security issues, please use the private process described in [SECURITY.md](SECURITY.md) instead of opening a public issue.

## Reporting Issues

- Search the [existing issues](https://github.com/cuminlo/foldclip/issues) first to avoid duplicates.
- Use the bug report template and fill in the required environment details, including your macOS version, chip, sync tool, and Local Cache diagnostics.
- Do not paste passwords, tokens, or private clipboard contents into an issue. Redact paths and snippets as needed.

## Development Setup

The macOS app is built with SwiftPM and links against the Rust `FoldclipFFI` XCFramework. Both build paths below require macOS 14 or later on Apple Silicon, Git, and Xcode Command Line Tools (`swift`).

Option 1 additionally requires a stable Rust toolchain installed via [rustup](https://rustup.rs/) and a full Xcode installation, because `scripts/build-macos-xcframework.sh` calls `xcodebuild -create-xcframework`, which is not available with Command Line Tools alone. Option 2 needs no Rust toolchain and works with Command Line Tools only.

Fork the repository, clone your fork, and create a branch for your change:

```bash
git clone https://github.com/<your-fork>/foldclip.git
cd foldclip
git switch -c <short-branch-name>
```

There are two supported ways to get the FFI artifacts needed by `swift test` and `scripts/bundle-macos-app.sh`.

### Option 1: Build the XCFramework locally with the script

This path builds `FoldclipFFI.xcframework` and the Swift UniFFI bindings from the Rust source in `core/` (requires full Xcode and Rust):

```bash
scripts/build-macos-xcframework.sh --install
swift test --package-path apps/macos -Xswiftc -warnings-as-errors
scripts/bundle-macos-app.sh
```

`scripts/build-macos-xcframework.sh` compiles `foldclip-ffi` and `uniffi-bindgen` for `aarch64-apple-darwin` (adding the Rust target through `rustup` if needed), runs `xcodebuild -create-xcframework`, and writes the outputs to `build/macos-ffi/`. With `--install`, it also copies the framework to `apps/macos/Vendor/FoldclipFFI.xcframework` and the generated Swift binding to `apps/macos/Sources/FoldclipCoreBridge/Generated/foldclip_ffi.swift`. Both destinations are ignored by Git.

The script builds in a temporary Cargo target directory and deletes it on exit unless `CARGO_TARGET_DIR` is set, so it does not leave `core/target/` behind.

### Option 2: Download prebuilt FFI artifacts from a public release

This path needs no Rust toolchain and no GitHub CLI authentication. It downloads `FoldclipFFI.xcframework.zip` and its published `.sha256` checksum from the public GitHub Release, verifies the checksum, and installs the artifacts into the same ignored paths as Option 1:

```bash
scripts/fetch-macos-ffi.sh --release v0.1.0
swift test --package-path apps/macos -Xswiftc -warnings-as-errors
scripts/bundle-macos-app.sh
```

Replace `v0.1.0` with the release tag you want to build against. Release assets are public and do not expire.

#### Optional: use a CI build artifact

If you need artifacts from a recent commit that has not been released, you can use the GitHub CLI instead:

```bash
gh auth login
scripts/fetch-macos-ffi.sh
```

Without arguments, the script downloads the `macos-ffi-arm64` artifact from the latest successful `ci.yml` run on the current branch; on `main` it resolves the CI run for the merged PR's head commit, because merged PRs are not re-tested on `main`. You can also pass `--branch <branch>` or `--run-id <id>`. This path requires an authenticated `gh` CLI, and CI artifacts expire: `.github/workflows/ci.yml` currently keeps them for 14 days (GitHub's maximum artifact retention is 90 days).

### Building and running the app

`scripts/bundle-macos-app.sh` builds the release binary if needed, assembles `Foldclip.app` at `apps/macos/dist/Foldclip.app` (ad-hoc signed unless `CODESIGN_IDENTITY` is set; see [docs/dev-workflow.md](docs/dev-workflow.md)), and reads the version from `core/Cargo.toml`. After running either build path, you can open it with:

```bash
open apps/macos/dist/Foldclip.app
```

Note for contributors with a Swift 6.4 Command Line Tools install: run `swift test --package-path apps/macos` directly rather than chaining `swift build && swift test`. If the first `swift test` after a `swift build` reports that the `TestingMacros` plugin is missing, rerun the same `swift test` command once.

## Rust Development

The maintainers' workflow avoids running `cargo build`, `cargo test`, and `cargo clippy` locally to conserve disk space and relies on GitHub Actions for full Rust builds. **That maintainer rule does not apply to contributors.** You are welcome to build, test, and lint the Rust workspace locally as much as you need.

From the repository root, run the core checks in `core/`:

```bash
cd core
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --no-deps
```

For a quick workspace-wide typecheck that keeps the checkout clean, `scripts/check-rust.sh` runs `cargo check` in an ephemeral target directory and removes it afterwards. If you do run Cargo directly, consider setting `CARGO_TARGET_DIR` to a temporary directory and removing it when you are done.

Format Rust files with `rustfmt --edition 2021 <files>` before committing. If you change `core/Cargo.toml` dependencies, keep `core/Cargo.lock` in sync as described in [`docs/dev-workflow.md`](docs/dev-workflow.md).

Shell scripts are checked with:

```bash
bash -n scripts/*.sh
shellcheck scripts/*.sh
```

## Project Invariants

Please keep these architecture rules in mind when contributing:

- **Business logic lives in the core.** File naming, deduplication, frontmatter parsing, search ordering, file watching, garbage collection, and Reconcile live in `core/` (`foldclip-core`). Native clients such as the macOS app must not scan or parse the Sync Folder themselves or reimplement search.
- **The Sync Folder stays pure.** Local-only data—including the Local Cache (`index.db`, WAL/SHM files, cached thumbnails) and device-local preferences such as shortcuts, app blacklists, and window positions—must never be written into the Sync Folder.
- **One-way event flow.** Every change (local clipboard capture, UI edits, or external file changes) flows through `foldclip-core`, which updates disk and the Local Cache and notifies the UI through the core event listener.
- **Use the project vocabulary.** See [`GLOSSARY.md`](GLOSSARY.md) for terms such as Sync Folder, Clip, Sidecar, Local Cache, Reconcile, and Snippet, and follow [`CODING_STANDARDS.md`](CODING_STANDARDS.md) for repository review conventions.

## Submitting Pull Requests

1. Keep each pull request focused on one issue or change, and reference the related issue.
2. Follow the pull request template and complete the checklist.
3. Include tests for behavior changes when possible and explain how you verified the change. Run the narrowest relevant checks while developing and the affected test suites before opening the pull request; CI will also run the full Rust, Swift, and shell checks.
4. Update documentation when user-visible behavior or workflows change. Release notes are published on [GitHub Releases](https://github.com/cuminlo/foldclip/releases); the repository does not maintain a CHANGELOG file, so please do not add one.

New to the codebase? [`docs/core-architecture.md`](docs/core-architecture.md), [`docs/storage-protocol.md`](docs/storage-protocol.md), and [`docs/product-spec.md`](docs/product-spec.md) describe the architecture, on-disk format, and product behavior.
