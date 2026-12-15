# AGENTS.md

## Project Overview

Foldclip is a cross-platform native clipboard and snippet manager (**macOS** + **Android**) built around the **Folder-as-Database** model.

- **Shared Core**: Rust (`core/`) with Mozilla UniFFI bindings
- **macOS Client**: Native Swift / SwiftUI / AppKit (`apps/macos/`)
- **Android Client**: Native Kotlin / Jetpack Compose (`apps/android/`)

## Planned Repository Layout

```text
foldclip/
├── core/                  # Rust workspace: foldclip-core, foldclip-ffi (UniFFI), foldclip-cli
├── apps/
│   ├── macos/             # Native macOS app (Xcode / SwiftPM)
│   └── android/           # Native Android app (Gradle)
├── docs/
│   ├── adr/               # Architecture Decision Records
│   ├── agents/            # Agent workflow & tracker conventions
│   ├── storage-protocol.md
│   └── product-spec.md
├── scripts/               # Cross-compilation & benchmark scripts
├── GLOSSARY.md
├── LICENSE
└── README.md
```

## Architectural Invariants

1. **Core-Only Business Logic**: File naming, deduplication, frontmatter parsing, search ranking, file watching, GC, and **Reconcile** live 100% in `foldclip-core`. Native UIs must never scan or parse the **Sync Folder** directly or implement their own search.
2. **Pure Sync Folder**: **Local Cache** (`index.db`, WAL/SHM files, cached thumbnails) and device-local preferences (shortcuts, app blacklists, window placement) must never be written into the **Sync Folder**.
3. **Unidirectional Event Flow**: All mutations (local clipboard capture, UI edits, or external file changes) flow through `foldclip-core`, which updates disk and **Local Cache** and notifies UIs via `CoreEventListener`.

## Performance & Memory Budget (< 200 MB)

- **Target Footprint**: 40–80 MB idle, ≤ 150 MB peak (hard ceiling: 200 MB).
- **Mandatory Constraints**:
  1. List queries return lightweight summaries only (`preview_text`); full text payloads and original images load lazily on demand.
  2. Text **Clip** > 2 MB is saved in full on disk, but FTS5 indexes only the first 64 KB.
  3. Lists render only downsampled disk-cached thumbnails; full images decode only when explicitly previewed and release on panel close.
  4. File Watcher debounces bursts with a 300 ms sliding window and batches **Local Cache** updates inside a single SQLite transaction.
  5. Inactive clients trim image caches and run `PRAGMA shrink_memory` when hidden > 15s or on `onTrimMemory`.

## Build & CI Workflow (Low Local Disk)

1. **CI-First Rust Workflow**: All Rust compilation, tests, `clippy`, and benchmarks run on GitHub Actions (`.github/workflows/ci.yml`). Do **not** run `cargo build`, `cargo test`, or `cargo clippy` locally, and do **not** keep `core/target/` on the local machine.
2. **Android Cloud Build**: Full Android builds (`cargo-ndk` compiling `arm64-v8a` `.so` + `uniffi-bindgen` + `./gradlew assembleDebug`) run on GitHub Actions and upload APK artifacts. Do not install Android Studio, NDK, Gradle, or emulators locally; test on device via `gh run download` + `adb install -r`.
3. **macOS FFI Artifacts**: `foldclip-ffi` binaries and Swift bindings for macOS are built on GitHub Actions. Local development consumes only the lightweight prebuilt artifacts or downloads the CI-built `.app`.
4. **Git Branch & Push Convention**: Feature branches may be pushed directly (`git push`) to trigger CI and checked via `gh run watch` / `gh run view --log-failed`. Merging into `main` and closing GitHub Issues still require explicit user confirmation.

## Key Docs

- Domain vocabulary: [`GLOSSARY.md`](GLOSSARY.md)
- Architecture decisions: [`docs/adr/`](docs/adr/)
- Disk layout & sync safety: [`docs/storage-protocol.md`](docs/storage-protocol.md)
- UX & platform specs: [`docs/product-spec.md`](docs/product-spec.md)

## Agent skills

### Issue tracker

Issues and specs for this repo are tracked in GitHub Issues (`cuminlo/foldclip`). See `docs/agents/issue-tracker.md`.

### Triage labels

Uses the five default triage labels (`needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`). See `docs/agents/triage-labels.md`.

### Domain docs

Single-context layout (`GLOSSARY.md` and `docs/adr/` at the repo root). See `docs/agents/domain.md`.
