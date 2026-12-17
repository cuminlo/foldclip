# Foldclip

**English** | [简体中文](README.zh-CN.md)

Foldclip is an open-source clipboard manager for macOS that keeps your clipboard history, pinned items, and reusable text snippets as plain files in a folder you control. Sync it with any folder-sync tool you already use; edit snippets with any text editor.

## Screenshots

<p align="center">
  <img src="assets/screenshots/panel-history-search-dark.png" alt="Foldclip's dark History panel showing search results for “git”" width="360">
  <img src="assets/screenshots/panel-history-collapsed-light.png" alt="Foldclip's light History panel in its default collapsed state, with Fold Groups 11–20 and 21–30 folded" width="360">
</p>

<p align="center">
  <img src="assets/screenshots/snippet-manager-dark.png" alt="Foldclip's dark Snippet Manager showing the expanded 常用回复 group and its settings" width="760">
</p>

## Why Foldclip

Most clipboard managers store everything in a single database. Maccy is fast and minimal, with its history in one SQLite file and no snippets. Clipy adds snippets and groups, but still revolves around its own database. Foldclip keeps what both do well — keyboard-first search, Fold Groups, and snippets — and stores every clip as an ordinary file in a **Sync Folder**:

- **Folder as database** — history, pinned clips, and snippets live as plain text, markdown, and image files. No account, no proprietary cloud.
- **Bring your own sync** — point the Sync Folder at Syncthing, iCloud Drive, Dropbox, a Git repo, or a network share. Foldclip handles reconciliation when files change on other devices.
- **Snippets are just `.md` files** — organize them into groups, edit them inside the app or in your favorite editor, and keep them synced with the rest of the folder.
- **Import your existing data** — one-way import from Maccy and Clipy brings over your history, pinned clips, and snippets.
- **Rust core** — file naming, deduplication, frontmatter parsing, search ranking, file watching, garbage collection, and reconciliation all live in a shared Rust core, with native Swift/SwiftUI/AppKit UI on macOS.

## Install

Foldclip currently ships for **Apple Silicon Macs running macOS 14 (Sonoma) or later**.

### Homebrew

```sh
brew install --cask cuminlo/tap/foldclip
```

### GitHub Releases

Download `Foldclip-<version>-arm64.zip` from the [Releases page](https://github.com/cuminlo/foldclip/releases), unzip it, and move `Foldclip.app` to `/Applications`.

Release builds are currently ad-hoc signed and not notarized yet; see the [FAQ](#frequently-asked-questions) for the first-launch steps.

## Keyboard shortcuts

The default global hotkeys can be changed in Settings.

| Shortcut | Action |
| --- | --- |
| `⌘⇧V` | Open the History panel |
| `⌘⇧B` | Open the Snippets panel |
| `Tab` | Switch between History and Snippets |
| type text | Search the current view |
| `↑` `↓` `←` `→` | Move through the list; `→` opens the Fold Group side list |
| `↵` | Paste the selected item (or open a Fold Group) |
| `⌥↵` | Only fill the clipboard, without auto-pasting (File Clips become plain-text paths) |
| `Space` | Preview the selected item |
| `⌘P` | Pin or unpin the selected History Clip |
| `⌘S` | Save the selected text clip as a Snippet |
| `⌘⌫` or `⌥⌫` | Delete the selected item |
| `⌘1`–`⌘9`, `⌘0` | Quick-paste slot 1–9 or 10 (History, while not searching) |
| `Esc` | Clear search → close side list → close panel |

Selecting a clip writes it to the system clipboard. When auto-paste is enabled and Accessibility permission is granted, Foldclip reactivates the previous app and sends `⌘V`; otherwise the clip is copied with a notice.

## How it works

Foldclip's Sync Folder is the single source of truth. The macOS app never scans or parses the folder directly: the Rust core owns file naming, deduplication, frontmatter parsing, search ranking, file watching, garbage collection, and reconciliation, and pushes every change to the UI through one event stream.

The default Sync Folder is `~/.config/foldclip` (configurable in Settings):

```text
~/.config/foldclip/
├── config.toml                    # shared sync policy (retention, image limits, fold size)
├── .gitignore
├── history/                       # rolling history, sharded by UTC date
│   └── 2026-12-15/
│       ├── 015301842_a1b2c3d4.txt
│       └── 015301842_a1b2c3d4.meta.toml   # optional Sidecar (source app/device)
├── pinned/                        # pinned clips; exempt from cleanup
│   └── 20261215T015301842Z_a1b2c3d4.txt
└── snippets/                      # one directory per group, one .md per snippet
    └── 01_Work/
        ├── _folder.toml           # optional group metadata
        └── 01_Email address.md
```

Because everything is a regular file, you can drag a file into `pinned/` to pin it, move it out to unpin it, or edit any snippet with your own editor. Local-only data — the search index (`index.db`), thumbnails, and device preferences — stays outside the Sync Folder in `~/Library/Caches/com.foldclip.app/` and `~/Library/Application Support/com.foldclip.app/`.

The `foldclip-cli` binary in `core/` is an advanced utility for scripting a Sync Folder and exercising the core end to end.

## Privacy and permissions

### Accessibility permission

Foldclip asks for Accessibility permission only to:

- send `⌘V` to the previous app after a paste (auto-paste), and
- read the caret position so the panel can open next to your cursor.

Without the permission, Foldclip still works as a clipboard manager: selecting a clip copies it to the clipboard and shows a notice instead of pasting automatically. Auto-paste can also be turned off in Settings.

### Sensitive clipboard filtering

Foldclip polls the pasteboard for changes and skips content that should not be saved:

- **Internal writes** are marked and ignored so Foldclip never re-captures its own pastes.
- **Sensitive pasteboard markers** are respected (`org.nspasteboard.ConcealedType`, `org.nspasteboard.TransientType`, `org.nspasteboard.AutoGeneratedType`, `com.agilebits.onepassword`, `de.petermaurer.TransientPasteboardType`).
- **Built-in app blocklist** covers 1Password, Bitwarden, KeePassXC, Keychain Access, and Passwords; you can add your own bundle identifiers in Settings.
- **Limit:** apps that do not mark their clipboard content and are not on the blocklist cannot be detected automatically. Add those apps to the blocklist if their content should stay out of history.

### Network

Foldclip makes no network connections: there are no accounts, no telemetry, and no update checks; links in the About window are opened by your default browser when you click them. Clipboard content stays on this Mac: it is stored in your Sync Folder plus a local search index and thumbnails under `~/Library/Caches/com.foldclip.app/`. Any remote transfer is done solely by the sync tool you choose.

## Roadmap

No dates promised — these are the next milestones, in rough order:

- Android client (Kotlin / Jetpack Compose design is complete; implementation pending)
- Universal / Intel macOS builds
- Notarized `.dmg` builds signed with a Developer ID
- Automatic updates via Sparkle
- English translations of the technical docs under `docs/` (the docs are currently written in Chinese; see the [docs index](docs/README.md))

## Frequently asked questions

### macOS blocks Foldclip on first launch. What should I do?

Current builds are ad-hoc signed and not notarized, so macOS may warn that Foldclip cannot be opened because the developer cannot be verified.

- If you installed with Homebrew, the cask removes the quarantine flag for you.
- If you downloaded the ZIP from Releases: open `Foldclip.app` from Finder while holding `Control` (or right-click → **Open**), then confirm **Open**; or allow it under **System Settings › Privacy & Security → Open Anyway**.
- You can also remove the quarantine flag manually after moving the app to `/Applications`:

```sh
xattr -dr com.apple.quarantine /Applications/Foldclip.app
```

### Which sync tools are supported?

Any tool that syncs normal files without rewriting them: Syncthing, iCloud Drive, Dropbox, OneDrive, a Git repository, or a network share. Point the tool at your Sync Folder and Foldclip reconciles changes made on other devices. Syncthing conflict files (`*.sync-conflict-*`) are recognized, and conflicting snippet edits surface a reminder in the app.

### I already use Maccy or Clipy. Can I bring my data?

Yes. In Settings → Import Data, Foldclip can import from Maccy (`Storage.sqlite`: history and pinned clips) and Clipy (`sqlite.db`: history, snippet groups, and snippets). Import is one-way and read-only on the source. For old Clipy versions that store data in Realm, export `snippets.xml` from Clipy and use the "Import Clipy snippets.xml…" action instead.

### Do I need to grant Accessibility permission?

No. Accessibility is only needed for automatic paste and caret-based panel positioning. Everything else works without it.

### Is there an Intel or universal build?

Not yet. Current releases target Apple Silicon only; Intel/universal builds are on the roadmap.

## Contributing

Issues and pull requests are welcome. Before opening a PR, see:

- [docs/README.md](docs/README.md) — English index of the technical documentation
- [docs/dev-workflow.md](docs/dev-workflow.md) — build, test, and CI workflow
- [CODING_STANDARDS.md](CODING_STANDARDS.md) — review and design standards
- [GLOSSARY.md](GLOSSARY.md) — domain vocabulary

All full builds, tests, `clippy`, and benchmarks run in CI (`.github/workflows/ci.yml`).

## License

[MIT](LICENSE)
