# Foldclip Documentation

English index of Foldclip's technical documentation. The technical documents themselves are currently written in Chinese; English translations are on the [roadmap](../README.md#roadmap).

- [README](../README.md) (English) · [README.zh-CN.md](../README.zh-CN.md) (简体中文)

## Architecture and storage

- [Core architecture](core-architecture.md) — module map and navigation for `foldclip-core`, `foldclip-ffi`, and `foldclip-cli`.
- [Storage protocol](storage-protocol.md) — Sync Folder layout, file naming, frontmatter rules, Sidecar metadata, and sync-safety guarantees.
- [Glossary](../GLOSSARY.md) — domain vocabulary (Sync Folder, Clip, Fold Group, Snippet, Reconcile, …).
- [Coding standards](../CODING_STANDARDS.md) — review and design standards.

## Architecture decision records

- [ADR 0001 — Folder as Database](adr/0001-folder-as-database.md)
- [ADR 0002 — Rust core with UniFFI bindings](adr/0002-rust-core-with-uniffi.md)
- [ADR 0003 — UTC timestamps and hash filenames](adr/0003-utc-timestamp-and-hash-filenames.md)
- [ADR 0004 — Static snippets with whitelist frontmatter](adr/0004-static-snippets-with-whitelist-frontmatter.md)
- [ADR 0005 — Android sideload and hybrid capture](adr/0005-android-sideload-and-hybrid-capture.md)
- [ADR 0006 — Local-only file clip](adr/0006-local-only-file-clip.md)
- [ADR 0007 — Snippet filename follows title](adr/0007-placeholder-snippet-filename-yields-to-title.md)
- [ADR 0008 — Sequential paste state in client](adr/0008-sequential-paste-state-in-client.md)
- [ADR 0009 — Stable self-signed macOS identity](adr/0009-stable-self-signed-macos-identity.md)
- [ADR 0010 — Sync auto-copy candidate from core](adr/0010-sync-auto-copy-candidate-from-core.md)

## Product and development

- [Product spec](product-spec.md) — UX and platform behavior.
- [Android UI](android-ui.md) — Android client interface rules: three-layer text rule, design tokens, shared components, screen structure.
- [Development workflow](dev-workflow.md) — local checks, CI, FFI binding generation, and release artifacts.

## Research notes

- [Maccy and Clipy sync comparison](research/maccy-clipy-sync.md)
- [macOS AutoFill helper research](research/macos-autofill-helper.md)
- [Module size limits](research/module-size-limits.md)
- [SQLite query and index optimization](research/sqlite-query-and-index-optimization.md)

## Issue and agent workflow

- [Issue tracker](agents/issue-tracker.md) — how specs and issues are tracked.
- [Triage labels](agents/triage-labels.md) — default triage labels.
- [Domain docs](agents/domain.md) — where domain documents live.
