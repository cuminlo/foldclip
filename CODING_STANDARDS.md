# Coding Standards

Review-time standards for Foldclip. Tooling (`cargo fmt`, `cargo clippy -- -D warnings`, `cargo test`) enforces formatting and baseline lints; this document defines repository overrides and judgement-call standards that automated tools cannot check.

## Repository Overrides (Rust Best Practices)

When reviewing against `.agents/skills/rust-best-practices/SKILL.md`, treat the following as intentional repository conventions rather than violations:

- **Single crate error enum**: `FoldclipError` in `foldclip-core` is intentionally a single workspace-wide error type for straightforward UniFFI mapping.
- **Root re-exports beside `pub mod`**: `foldclip-core` exposes submodules as `pub mod` and re-exports primary types and functions at the crate root for ergonomics.
- **Internal `v0.x` evolution**: Workspace crates (`foldclip-core`, `foldclip-ffi`, `foldclip-cli`) are internal to this repository; `#[non_exhaustive]` is optional on public enums and structs until an external Semver contract exists.
- **Co-located unit tests vs. integration tests**: Keep lightweight unit tests that exercise private or `pub(crate)` internals co-located in `#[cfg(test)] mod tests` inside each module. Place public-API end-to-end tests, multi-module flows, and large test fixtures in the crate's `tests/` directory rather than inflating source modules.

## Judgement-Call Standards

### Memory & Streaming I/O (< 200 MB Budget)

- **Stream large payloads**: Hash verification, deduplication scans, and **Reconcile** reads must stream files through fixed-size buffers (`File::open` + chunked reads) instead of loading entire clip files with `fs::read`.
- **Stream batch mutations**: Do not buffer full file payloads into a `Vec` before opening a SQLite transaction; parse and persist one item at a time inside the transaction so peak memory stays O(1) payloads.
- **Bound on-demand payload reads**: Lazy loaders (such as full-text or image reads) must enforce `SyncConfig` size caps before allocating buffers.
- **Cheap pre-filtering first**: Check filename metadata, extension whitelists, and `metadata.len()` before opening files for BLAKE3 hashing.

### Sync Folder Safety & Path Hygiene

- **Relative paths for ignore checks**: Pass paths relative to the **Sync Folder** root—never absolute paths—to `should_ignore_path`, so dot-prefixed ancestor directories (such as `~/.config/foldclip`) are never misclassified.
- **POSIX relative path normalization**: Persist and return all `Sync Folder`-relative paths with forward slashes (`/`) regardless of host OS.
- **Boundary validation on constructed paths**: Reject empty values, path separators, and `..` segments when accepting caller-supplied extensions, directory names, or hash prefixes used to build disk paths.
- **Hands off manual user files**: Deduplication, cleanup, and **Sidecar** pairing must target only standard-named, extension-whitelisted files; leave manually placed or unrecognized files untouched.
- **Match magic bytes to file extensions**: Validate that detected container formats (`ImageFormat`) match the file's whitelisted extension; reject forged or mismatched extensions.

### Transactional Disk Mutations & Local Cache

- **Write-new-then-delete-old**: Always complete atomic write and post-write verification of a new **History Clip** before removing superseded duplicates or old **Sidecar** files.
- **Clean up partial failures**: If post-write hash verification or **Sidecar** persistence fails on a newly created path, remove the newly created file before returning the error.
- **Respect disabled options on overwrite**: When writing or overwriting a **Clip** with **Sidecar** disabled (or empty/whitespace-only origin metadata), remove any stale `.meta.toml` paired with that target path.
- **Protect zone root directories during cleanup and rollback**: Recursive parent cleanup after deletes or failed moves must stop before removing `history/`, `pinned/`, or `snippets/` root directories.
- **Track only indexed entries**: Only record successfully indexed files in `tracked_files` (or equivalent **Local Cache** state); never mark failed or corrupt files as up-to-date.

### Domain Consistency

- **Ubiquitous language**: Use the exact terms defined in [`GLOSSARY.md`](GLOSSARY.md) (`Sync Folder`, `Clip`, `History Clip`, `Pinned Clip`, `Sidecar`, `Local Cache`, `Reconcile`, `Snippet`, `Snippet Group`) in symbols, error messages, and docs. Even when an on-disk protocol filename uses another word (such as `_folder.toml`), Rust public types, error variants, and error messages must still use `SnippetGroup` rather than the forbidden term `Folder`.
- **Core-only domain logic**: Keep storage protocol parsing, deduplication, and search logic inside `foldclip-core`, leaving native clients (`apps/macos/`, `apps/android/`) purely presentational.

### Module Sizing & Test Layering

- **Split implementation files by responsibility**: When a single implementation file (excluding `#[cfg(test)]` test code) aggregates multiple orthogonal responsibilities (such as SQLite schema setup, disk stat snapshots, transactional reconciliation, and search queries), becomes difficult to navigate or review, or carries enough complexity that its responsibilities are no longer clear, split it into a directory module (`<module>/mod.rs` plus single-purpose private submodule files). There is no fixed line-count target: judge each implementation file by cohesion, clarity, and complexity, not by total directory size.
- **Preserve public API and visibility boundaries**: Keep all `pub mod` paths, `pub` signatures, and crate-root `pub use` re-exports unchanged when splitting a module. Declare internal submodules as private `mod` (re-exporting public items from `mod.rs` and sharing internal helpers via `pub(super)` / `pub(crate)`), and never widen private or `pub(crate)` items to `pub` solely to accommodate tests.
- **Separate unit and integration tests**: Keep `#[cfg(test)] mod tests` concise and focused on private or `pub(crate)` implementation details. Put end-to-end public-API tests, cross-module workflows, and shared binary fixtures in `tests/` (with shared helpers only for items used across multiple integration test binaries so `dead_code` lints stay clean).
