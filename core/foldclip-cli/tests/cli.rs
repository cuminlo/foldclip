//! End-to-end tests driving the `foldclip-cli` binary against temporary `Sync Folder`s.
//!
//! Every test spawns the real executable with an isolated `--cache-dir` so nothing touches the
//! user's `Local Cache`, and strips inherited `FOLDCLIP_*` overrides unless a test sets them on
//! purpose. Together the tests walk the full lifecycle from the issue: init → write → dedup →
//! pin/unpin → external files → incremental/full Reconcile → search → snippets.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use tempfile::TempDir;

const EXE: &str = env!("CARGO_BIN_EXE_foldclip-cli");

/// Smallest valid 1x1 RGBA PNG, used to exercise image clip writes.
const PNG_1X1: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x64, 0x60, 0xf8, 0x5f,
    0x0f, 0x00, 0x02, 0x87, 0x01, 0x80, 0xeb, 0x47, 0xba, 0x92, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

const UNCATEGORIZED: &str = "未分组 (Uncategorized)  (__uncategorized__)";

// --- Harness ----------------------------------------------------------------

/// An isolated `Sync Folder` + `Local Cache` pair plus a runner for the CLI binary.
struct Fixture {
    root: TempDir,
    sync: PathBuf,
    cache: PathBuf,
}

impl Fixture {
    /// Creates the fixture paths; the `Sync Folder` itself is created by `init`.
    fn new() -> Self {
        let root = tempfile::tempdir().expect("temp dir");
        let sync = root.path().join("sync");
        let cache = root.path().join("cache");
        Self { root, sync, cache }
    }

    /// Creates the fixture and runs `init` against it.
    fn initialized() -> Self {
        let fixture = Self::new();
        fixture.ok(&["init"]);
        fixture
    }

    fn sync_str(&self) -> &str {
        utf8(&self.sync)
    }

    /// Runs the binary against this fixture with a clean `FOLDCLIP_*` environment.
    fn run(&self, args: &[&str]) -> Output {
        clean_command(
            &[
                ("--sync-folder", self.sync_str()),
                ("--cache-dir", utf8(&self.cache)),
            ],
            args,
        )
        .output()
        .expect("spawn foldclip-cli")
    }

    /// Runs the binary expecting success and returns its stdout.
    fn ok(&self, args: &[&str]) -> String {
        success(self.run(args))
    }

    /// Runs the binary expecting failure and returns its stderr.
    fn fails(&self, args: &[&str]) -> String {
        failure(self.run(args))
    }

    /// Runs the binary expecting a write and returns the relative path it reports.
    fn written(&self, args: &[&str]) -> String {
        written_path(&self.ok(args)).to_owned()
    }

    /// Runs `pin`/`unpin` and returns the destination relative path it reports.
    fn moved(&self, args: &[&str]) -> String {
        self.ok(args)
            .split_once(" -> ")
            .map(|(_, target)| target.trim_end().to_owned())
            .expect("move output")
    }

    /// Writes `config.toml` inside the `Sync Folder`.
    fn write_config(&self, contents: &str) {
        fs::write(self.sync.join("config.toml"), contents).expect("write config.toml");
    }

    /// Writes a file at `relative` inside the `Sync Folder`, creating parent directories.
    fn write_sync_file(&self, relative: &str, bytes: &[u8]) {
        let path = self.sync.join(relative);
        fs::create_dir_all(path.parent().expect("parent dir")).expect("create parent dirs");
        fs::write(&path, bytes).expect("write file");
    }

    /// Writes an auxiliary file next to (never inside) the `Sync Folder` and returns its path.
    fn write_aux_file(&self, name: &str, bytes: &[u8]) -> String {
        let path = self.root.path().join(name);
        fs::write(&path, bytes).expect("write auxiliary file");
        utf8(&path).to_owned()
    }

    /// Every file under the `Sync Folder`'s `zone` directory, as `zone`-relative paths, sorted.
    fn zone_files(&self, zone: &str) -> Vec<String> {
        let mut files = Vec::new();
        if self.sync.join(zone).is_dir() {
            collect_files(&self.sync.join(zone), zone, &mut files);
        }
        files.sort();
        files
    }
}

fn utf8(path: &Path) -> &str {
    path.to_str().expect("utf-8 path")
}

/// Prepends the `--cache-dir` flag so a sandboxed run never touches the real user cache.
fn with_cache_dir<'a>(cache: &'a str, args: &[&'a str]) -> Vec<&'a str> {
    let mut all = vec!["--cache-dir", cache];
    all.extend_from_slice(args);
    all
}

/// Builds a `foldclip-cli` command from `(flag, value)` pairs and positional arguments with every
/// `FOLDCLIP_*` override removed, so tests never inherit the developer's real settings.
fn clean_command(flags: &[(&str, &str)], args: &[&str]) -> Command {
    let mut command = Command::new(EXE);
    for (flag, value) in flags {
        command.arg(flag).arg(value);
    }
    command
        .args(args)
        .env_remove("FOLDCLIP_SYNC_FOLDER")
        .env_remove("FOLDCLIP_CACHE_DIR");
    command
}

/// Home-directory environment pointing every platform default (home, cache, LocalAppData) at a
/// temporary root, so default-path tests never touch the real user directories.
struct SandboxHome {
    root: TempDir,
}

impl SandboxHome {
    fn new() -> Self {
        Self {
            root: tempfile::tempdir().expect("temp dir"),
        }
    }

    fn path(&self) -> &Path {
        self.root.path()
    }

    /// `HOME`/`USERPROFILE`/`XDG_CACHE_HOME`/`LOCALAPPDATA` values for this sandbox.
    fn env(&self) -> Vec<(String, String)> {
        [
            ("HOME", self.root.path().join("home")),
            ("USERPROFILE", self.root.path().join("home")),
            ("XDG_CACHE_HOME", self.root.path().join("xdg-cache")),
            ("LOCALAPPDATA", self.root.path().join("localappdata")),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), utf8(&value).to_owned()))
        .collect()
    }

    /// Platform directory the CLI picks as its default user cache root.
    fn default_cache_root(&self) -> PathBuf {
        let root = self.root.path();
        if cfg!(target_os = "macos") {
            root.join("home/Library/Caches")
        } else if cfg!(target_os = "windows") {
            root.join("localappdata")
        } else {
            root.join("xdg-cache")
        }
    }

    /// Runs the binary with the sandbox environment plus `extra` overrides.
    fn run(&self, extra: &[(&str, &str)], args: &[&str]) -> Output {
        let mut command = clean_command(&[], args);
        for (key, value) in self.env() {
            command.env(key, value);
        }
        for (key, value) in extra {
            command.env(key, value);
        }
        command.output().expect("spawn foldclip-cli")
    }

    fn ok(&self, extra: &[(&str, &str)], args: &[&str]) -> String {
        success(self.run(extra, args))
    }

    fn fails(&self, extra: &[(&str, &str)], args: &[&str]) -> String {
        failure(self.run(extra, args))
    }
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn success(output: Output) -> String {
    assert!(
        output.status.success(),
        "expected success, got {}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        stdout(&output),
        stderr(&output)
    );
    stdout(&output)
}

fn failure(output: Output) -> String {
    assert!(
        !output.status.success(),
        "expected failure, got success\nstdout:\n{}",
        stdout(&output)
    );
    stderr(&output)
}

/// Returns the relative path printed by a `Wrote … History Clip: <path>` line.
fn written_path(out: &str) -> &str {
    out.lines()
        .find_map(|line| line.split_once(" History Clip: ").map(|(_, path)| path))
        .unwrap_or_else(|| panic!("no written clip line in:\n{out}"))
}

/// Returns the value of the single `  key: value` line in `out`.
fn field<'a>(out: &'a str, key: &str) -> &'a str {
    out.lines()
        .find_map(|line| line.strip_prefix(&format!("  {key}: ")))
        .unwrap_or_else(|| panic!("no `{key}:` line in:\n{out}"))
}

/// Every file under `dir` as POSIX-style relative paths, sorted.
fn files_under(dir: &Path) -> Vec<String> {
    let mut files = Vec::new();
    if dir.is_dir() {
        collect_files(dir, "", &mut files);
    }
    files.sort();
    files
}

fn collect_files(dir: &Path, prefix: &str, out: &mut Vec<String>) {
    for entry in fs::read_dir(dir).expect("read dir") {
        let entry = entry.expect("dir entry");
        let name = entry.file_name().to_string_lossy().into_owned();
        let relative = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        if entry.file_type().expect("file type").is_dir() {
            collect_files(&entry.path(), &relative, out);
        } else {
            out.push(relative);
        }
    }
}

fn top_level_entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .expect("read dir")
        .map(|entry| {
            entry
                .expect("dir entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

fn is_lowercase_hex(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

// --- init & config ----------------------------------------------------------

#[test]
fn init_creates_skeleton_and_keeps_cache_outside_sync_folder() {
    let fixture = Fixture::new();
    let out = fixture.ok(&["init"]);
    assert_eq!(
        out,
        format!(
            "Initialized Sync Folder: {}\nLocal Cache: {}\n",
            fixture.sync_str(),
            utf8(&fixture.cache)
        )
    );
    assert_eq!(
        top_level_entries(&fixture.sync),
        [".gitignore", "history", "pinned", "snippets"]
    );
    assert!(
        fixture.cache.join("index.db").is_file(),
        "Local Cache lives outside the Sync Folder"
    );
    assert!(fixture.sync.join(".gitignore").is_file());
}

#[test]
fn init_is_idempotent() {
    let fixture = Fixture::new();
    fixture.ok(&["init"]);
    let gitignore = fs::read_to_string(fixture.sync.join(".gitignore")).expect("read .gitignore");
    fixture.ok(&["init"]);
    assert_eq!(
        fs::read_to_string(fixture.sync.join(".gitignore")).expect("read .gitignore"),
        gitignore
    );
    assert_eq!(
        top_level_entries(&fixture.sync),
        [".gitignore", "history", "pinned", "snippets"]
    );
}

#[test]
fn config_prints_defaults_then_toml_values_and_warns_on_bad_fields() {
    let fixture = Fixture::initialized();
    let out = fixture.ok(&["config"]);
    assert_eq!(
        out,
        format!(
            "Sync Folder: {sync}\n\
             config.toml: missing (using defaults)\n\
             history.max_items = 10000\n\
             history.max_age_days = 365\n\
             history.max_image_size_mb = 10\n\
             history.max_text_size_mb = 10\n\
             history.move_to_top_on_paste = true\n\
             display.default_visible_history = 10\n\
             display.fold_group_size = 10\n",
            sync = fixture.sync_str()
        )
    );

    fixture.write_config("[history]\nmax_items = 7\nmove_to_top_on_paste = false\n\n[display]\nfold_group_size = 4\n");
    let out = fixture.ok(&["config"]);
    assert!(out.contains("config.toml: present\n"), "{out}");
    assert!(out.contains("history.max_items = 7\n"), "{out}");
    assert!(
        out.contains("history.move_to_top_on_paste = false\n"),
        "{out}"
    );
    assert!(out.contains("display.fold_group_size = 4\n"), "{out}");
    assert!(
        out.contains("history.max_age_days = 365\n"),
        "untouched fields keep defaults:\n{out}"
    );

    fixture.write_config("[history]\nmax_items = \"many\"\n");
    let output = fixture.run(&["config"]);
    assert!(
        output.status.success(),
        "bad fields fall back instead of failing"
    );
    let err = stderr(&output);
    let mut warnings = err.lines();
    assert_eq!(
        warnings.next(),
        Some("warning [schema]: missing field; using default 1")
    );
    assert_eq!(
        warnings.next(),
        Some("warning [history.max_items]: expected integer, got string; using default 10000")
    );
    assert!(stdout(&output).contains("history.max_items = 10000\n"));
}

// --- add / dedup ------------------------------------------------------------

#[test]
fn add_text_writes_deduplicates_and_reports_the_outcome() {
    let fixture = Fixture::initialized();
    let first = fixture.ok(&["add", "text", "hello world"]);
    let first_path = written_path(&first);
    let hash = field(&first, "hash");
    assert!(
        first_path.starts_with("history/") && first_path.ends_with(".txt"),
        "{first_path}"
    );
    assert!(is_lowercase_hex(hash) && hash.len() == 64, "{hash}");
    assert_eq!(
        first,
        format!("Wrote text History Clip: {first_path}\n  hash: {hash}\n  bytes: 11\n")
    );
    assert_eq!(
        fs::read_to_string(fixture.sync.join(first_path)).expect("read clip"),
        "hello world"
    );
    assert_eq!(fixture.zone_files("history"), [first_path.to_owned()]);

    let second = fixture.ok(&["add", "text", "hello world"]);
    let second_path = written_path(&second);
    assert_eq!(
        second,
        format!(
            "Wrote text History Clip: {second_path}\n  hash: {hash}\n  bytes: 11\n  deduplicated: removed 1 duplicate(s)\n    - {first_path}\n"
        )
    );
    assert_ne!(second_path, first_path, "the newer write survives");
    assert_eq!(fixture.zone_files("history"), [second_path.to_owned()]);

    let stats = fixture.ok(&["stats"]);
    assert!(
        stats.contains("History Clips: 1\n") && stats.contains("Pinned Clips: 0\n"),
        "{stats}"
    );
}

#[test]
fn add_text_keeps_control_characters_on_one_line_and_honours_double_dash() {
    let fixture = Fixture::initialized();
    fixture.ok(&["add", "text", "line one\nline\ttwo\\slash"]);
    fixture.ok(&["add", "text", "--", "--sync-folder"]);
    let list = fixture.ok(&["list"]);
    assert!(
        list.contains("| line one\\nline\\ttwo\\\\slash\n"),
        "{list}"
    );
    assert!(list.contains("| --sync-folder\n"), "{list}");

    let err = fixture.fails(&["add", "text", "-looks-like-a-flag"]);
    assert!(err.contains("unknown option: -looks-like-a-flag"), "{err}");
}

#[test]
fn negative_positionals_and_leading_double_dash_work_end_to_end() {
    let fixture = Fixture::initialized();
    fixture.ok(&["add", "text", "-42"]);
    let list = fixture.ok(&["list"]);
    assert!(list.contains("| -42\n"), "{list}");

    let search = fixture.ok(&["search", "-42"]);
    assert!(search.contains("-42"), "{search}");

    assert_eq!(
        fixture.ok(&["--", "snippets", fixture.sync_str()]),
        "Snippet Groups (0):\n  (none)\n"
    );
    fixture.ok(&["--", "add", "text", "--sync-folder"]);
    assert!(fixture.ok(&["list"]).contains("| --sync-folder\n"));
}

#[test]
fn add_file_requires_a_readable_utf8_text_file() {
    let fixture = Fixture::initialized();
    let source = fixture.write_aux_file("note.md", b"from a file");
    let path = fixture.written(&["add", "file", &source]);
    assert_eq!(
        fs::read_to_string(fixture.sync.join(path)).expect("read clip"),
        "from a file"
    );

    let binary = fixture.write_aux_file("binary.bin", &[0xff, 0xfe, 0x00]);
    let err = fixture.fails(&["add", "file", &binary]);
    assert!(
        err.contains(&format!("file is not valid UTF-8: {binary}")),
        "{err}"
    );

    let missing = fixture.root.path().join("missing.txt");
    let err = fixture.fails(&["add", "file", utf8(&missing)]);
    assert!(err.contains("cannot read"), "{err}");
    assert!(
        fixture.zone_files("history").len() == 1,
        "failed writes leave nothing behind"
    );
}

#[test]
fn add_image_validates_the_payload_and_reports_dimensions() {
    let fixture = Fixture::initialized();
    let png = fixture.write_aux_file("dot.png", PNG_1X1);
    let out = fixture.ok(&["add", "image", &png]);
    let path = written_path(&out);
    assert!(
        path.starts_with("history/") && path.ends_with(".png"),
        "{path}"
    );
    assert_eq!(
        out,
        format!(
            "Wrote image History Clip: {path}\n  hash: {}\n  bytes: 70\n  dimensions: 1x1\n",
            field(&out, "hash")
        )
    );
    assert_eq!(
        fs::read(fixture.sync.join(path)).expect("read image"),
        PNG_1X1
    );
    assert!(fixture.ok(&["list"]).contains("<image 1x1>\n"));

    let garbage = fixture.write_aux_file("garbage.png", b"not a png");
    let err = fixture.fails(&["add", "image", &garbage]);
    assert!(err.starts_with("Error: ") && err.contains("image"), "{err}");
    assert_eq!(
        fixture.zone_files("history").len(),
        1,
        "garbage never lands in history/"
    );
}

// --- pin / unpin ------------------------------------------------------------

#[test]
fn pin_and_unpin_move_the_clip_and_pinned_duplicates_are_skipped() {
    let fixture = Fixture::initialized();
    let added = fixture.ok(&["add", "text", "pin me"]);
    let history_path = written_path(&added);
    let hash = field(&added, "hash");

    let out = fixture.ok(&["pin", history_path]);
    let pinned_path = out
        .strip_prefix(&format!("Pinned Clip: {history_path} -> "))
        .and_then(|rest| rest.strip_suffix('\n'))
        .unwrap_or_else(|| panic!("unexpected pin output:\n{out}"));
    assert!(
        pinned_path.starts_with("pinned/") && pinned_path.ends_with(".txt"),
        "{pinned_path}"
    );
    assert!(fixture.sync.join(pinned_path).is_file());
    assert!(!fixture.sync.join(history_path).exists());
    let stats = fixture.ok(&["stats"]);
    assert!(
        stats.contains("History Clips: 0\n") && stats.contains("Pinned Clips: 1\n"),
        "{stats}"
    );
    let list = fixture.ok(&["list"]);
    assert!(
        list.contains("Pinned Clips (1):\n  [p1] ") && list.contains(pinned_path),
        "{list}"
    );
    assert!(
        list.contains("Visible History Clips (0 of 0):\n  (none)\n"),
        "{list}"
    );

    let skipped = fixture.ok(&["add", "text", "pin me"]);
    assert_eq!(
        skipped,
        format!(
            "Skipped write: identical Pinned Clip already exists: {pinned_path}\n  hash: {hash}\n"
        )
    );
    assert!(fixture.zone_files("history").is_empty());

    let out = fixture.ok(&["unpin", pinned_path]);
    let restored = out
        .strip_prefix(&format!("Unpinned Clip: {pinned_path} -> "))
        .and_then(|rest| rest.strip_suffix('\n'))
        .unwrap_or_else(|| panic!("unexpected unpin output:\n{out}"));
    assert!(restored.starts_with("history/"), "{restored}");
    assert!(!fixture.sync.join(pinned_path).exists());
    assert_eq!(
        fs::read_to_string(fixture.sync.join(restored)).expect("read clip"),
        "pin me"
    );
    let stats = fixture.ok(&["stats"]);
    assert!(
        stats.contains("History Clips: 1\n") && stats.contains("Pinned Clips: 0\n"),
        "{stats}"
    );

    let err = fixture.fails(&["pin", "history/2026-01-01/000000000_deadbeef.txt"]);
    assert!(err.starts_with("Error: "), "{err}");
    let err = fixture.fails(&["unpin", history_path]);
    assert!(err.starts_with("Error: "), "{err}");
}

// --- list & fold groups -----------------------------------------------------

#[test]
fn list_renders_pinned_visible_and_fold_groups_with_expand() {
    let fixture = Fixture::initialized();
    fixture.write_config("[display]\ndefault_visible_history = 3\nfold_group_size = 2\n");
    for index in 1..=9 {
        fixture.ok(&["add", "text", &format!("clip {index:02}")]);
    }
    let pinned_source = fixture.written(&["add", "text", "pinned clip"]);
    let pinned_path = fixture.moved(&["pin", &pinned_source]);

    let list = fixture.ok(&["list"]);
    let mut lines = list.lines();
    let header = format!("Sync Folder: {}", fixture.sync_str());
    assert_eq!(lines.next(), Some(header.as_str()));
    assert_eq!(lines.next(), Some("Pinned Clips (1):"));
    let pinned_line = lines.next().expect("pinned line");
    assert!(
        pinned_line.starts_with("  [p1] ")
            && pinned_line.contains(&format!("  text  11 B  {pinned_path}  | pinned clip")),
        "{pinned_line}"
    );
    assert_eq!(lines.next(), Some("Visible History Clips (3 of 9):"));
    for rank in 1..=3 {
        let line = lines.next().expect("visible line");
        assert!(
            line.starts_with(&format!("  [{rank}] "))
                && line.contains("  text  7 B  history/")
                && line.ends_with(&format!("| clip {:02}", 10 - rank)),
            "{line}"
        );
    }
    assert_eq!(lines.next(), Some("Fold Groups (3):"));
    assert_eq!(lines.next(), Some("  [0] ranks 4-5 (2 clips)"));
    assert_eq!(lines.next(), Some("  [1] ranks 6-7 (2 clips)"));
    assert_eq!(lines.next(), Some("  [2] ranks 8-9 (2 clips)"));
    assert_eq!(lines.next(), None);

    let expanded = fixture.ok(&["list", "--expand", "1"]);
    let expanded_section = expanded
        .split("Expanded Fold Group 1 (ranks 6-7):\n")
        .nth(1)
        .unwrap_or_else(|| panic!("missing expanded section:\n{expanded}"));
    let expanded_lines: Vec<&str> = expanded_section.lines().collect();
    assert_eq!(expanded_lines.len(), 2, "{expanded_lines:?}");
    assert!(
        expanded_lines[0].starts_with("  [6] ") && expanded_lines[0].ends_with("| clip 04"),
        "{expanded_lines:?}"
    );
    assert!(
        expanded_lines[1].starts_with("  [7] ") && expanded_lines[1].ends_with("| clip 03"),
        "{expanded_lines:?}"
    );

    let err = fixture.fails(&["list", "--expand", "3"]);
    assert!(
        err.ends_with(
            "Error: fold group index 3 does not exist (3 fold group(s); valid range 0..3)\nRun 'foldclip-cli --help' for usage.\n"
        ),
        "{err}"
    );
}

#[test]
fn list_on_an_empty_sync_folder_prints_placeholders() {
    let fixture = Fixture::initialized();
    let out = fixture.ok(&["list"]);
    assert_eq!(
        out,
        format!(
            "Sync Folder: {sync}\nPinned Clips (0):\n  (none)\nVisible History Clips (0 of 0):\n  (none)\nFold Groups (0):\n  (none)\n",
            sync = fixture.sync_str()
        )
    );
}

// --- reconcile --------------------------------------------------------------

#[test]
fn reconcile_picks_up_external_files_incrementally_and_fully() {
    let fixture = Fixture::initialized();
    let external = "history/2026-01-02/030405000_deadbeef.txt";
    fixture.write_sync_file(external, b"external clip alpha");
    let header = format!("Reconcile (incremental): {}\n", fixture.sync_str());
    let snippets_unchanged = "  Snippets: added=0 updated=0 removed=0 unchanged=0\n";

    let out = fixture.ok(&["reconcile"]);
    assert_eq!(out, format!("{header}  Clips: added=1 updated=0 removed=0 unchanged=0\n{snippets_unchanged}  Warnings: 0\n"));
    let search = fixture.ok(&["search", "external"]);
    assert!(
        search.contains("Clips (1):\n") && search.contains(external),
        "{search}"
    );

    fixture.write_sync_file(external, b"external clip alpha edited");
    let out = fixture.ok(&["reconcile"]);
    assert!(
        out.contains("  Clips: added=0 updated=1 removed=0 unchanged=0\n"),
        "{out}"
    );

    let out = fixture.ok(&["reconcile"]);
    assert!(
        out.contains("  Clips: added=0 updated=0 removed=0 unchanged=1\n"),
        "{out}"
    );

    let out = fixture.ok(&["reconcile", "--full"]);
    assert!(
        out.contains(&format!("Reconcile (full): {}\n", fixture.sync_str())),
        "{out}"
    );
    assert!(
        out.contains("  Clips: added=1 updated=0 removed=0 unchanged=0\n"),
        "{out}"
    );

    let invalid = "history/2026-01-02/030406000_0badf00d.txt";
    fixture.write_sync_file(invalid, &[0xff, 0xfe]);
    let output = fixture.run(&["reconcile"]);
    assert!(
        output.status.success(),
        "invalid files warn instead of failing"
    );
    assert_eq!(stdout(&output), format!("{header}  Clips: added=0 updated=0 removed=0 unchanged=1\n{snippets_unchanged}  Warnings: 1\n"));
    let err = stderr(&output);
    assert!(
        err.starts_with(&format!("warning [InvalidUtf8] {invalid}: ")),
        "{err}"
    );
    assert!(fixture.ok(&["stats"]).contains("History Clips: 1\n"));

    fs::remove_file(fixture.sync.join(external)).expect("remove external clip");
    let out = fixture.ok(&["reconcile"]);
    assert!(
        out.contains("  Clips: added=0 updated=0 removed=1 unchanged=0\n"),
        "{out}"
    );
}

#[test]
fn gc_enforces_history_limits_from_config() {
    let fixture = Fixture::initialized();
    fixture.write_config("[history]\nmax_items = 1\nmax_age_days = 0\n");
    fixture.write_sync_file("history/2026-01-02/030405000_aaaaaaaa.txt", b"older clip");
    fixture.write_sync_file("history/2026-01-02/030406000_bbbbbbbb.txt", b"newer clip");

    let out = fixture.ok(&["gc"]);
    assert_eq!(
        out,
        format!(
            "GC ({})\n  Clips removed: 1\n  Sidecars removed: 0\n  Conflict copies removed: 0\n  Thumbnails removed: 0\n  Empty date dirs removed: 0\n",
            fixture.sync_str()
        )
    );
    assert_eq!(
        fixture.zone_files("history"),
        vec!["history/2026-01-02/030406000_bbbbbbbb.txt".to_owned()]
    );
    assert!(fixture.ok(&["stats"]).contains("History Clips: 1\n"));
}

#[test]
fn reconcile_full_rebuilds_index_db_from_scratch() {
    let fixture = Fixture::initialized();
    fixture.ok(&["add", "text", "rebuilt clip"]);
    assert!(fixture.cache.join("index.db").is_file());
    let out = fixture.ok(&["reconcile", "--full"]);
    assert!(
        out.contains("Reconcile (full): ")
            && out.contains("  Clips: added=1 updated=0 removed=0 unchanged=0\n"),
        "{out}"
    );
    assert!(fixture.ok(&["stats"]).contains("History Clips: 1\n"));
}

// --- search -----------------------------------------------------------------

#[test]
fn search_filters_by_scope_and_limit() {
    let fixture = Fixture::initialized();
    fixture.ok(&["add", "text", "alpha bravo charlie"]);
    fixture.ok(&["add", "text", "bravo delta echo"]);
    fixture.ok(&["add", "text", "gamma epsilon"]);
    fixture.ok(&["snippets", "group-add", "Work", "--order", "5"]);
    fixture.ok(&[
        "snippets",
        "add",
        "Greeting",
        "hello bravo",
        "--group",
        "Work",
        "--order",
        "1",
    ]);

    let out = fixture.ok(&["search", "bravo"]);
    assert!(
        out.starts_with("Search \"bravo\" (scope: all, limit: 50):\n"),
        "{out}"
    );
    assert!(
        out.contains("Clips (2):\n") && out.contains("Snippets (1):\n"),
        "{out}"
    );
    assert!(
        out.contains("[1] Greeting  (Work)  snippets/05_Work/01_Greeting.md\n"),
        "{out}"
    );

    let out = fixture.ok(&["search", "bravo", "--scope", "clips"]);
    assert!(
        out.starts_with("Search \"bravo\" (scope: clips, limit: 50):\n"),
        "{out}"
    );
    assert!(
        out.contains("Clips (2):\n") && !out.contains("Snippets"),
        "{out}"
    );

    let out = fixture.ok(&["search", "bravo", "--scope", "snippets"]);
    assert!(
        out.starts_with("Search \"bravo\" (scope: snippets, limit: 50):\n"),
        "{out}"
    );
    assert!(
        out.contains("Snippets (1):\n") && !out.contains("Clips"),
        "{out}"
    );

    let out = fixture.ok(&["search", "bravo", "--limit", "1"]);
    assert!(
        out.contains("Clips (1):\n") && out.contains("Snippets (1):\n"),
        "{out}"
    );

    let out = fixture.ok(&["search", "zzz"]);
    assert_eq!(
        out,
        "Search \"zzz\" (scope: all, limit: 50):\nClips (0):\n  (none)\nSnippets (0):\n  (none)\n"
    );
}

// --- snippets ---------------------------------------------------------------

#[test]
fn snippets_lifecycle_covers_groups_add_list_show_and_selectors() {
    let fixture = Fixture::initialized();
    assert_eq!(
        fixture.ok(&["snippets", "group-add", "Work", "--order", "5"]),
        "Created Snippet Group: Work\n  id: snippets/05_Work\n"
    );
    assert!(fixture.sync.join("snippets/05_Work").is_dir());
    assert_eq!(
        fixture.fails(&["snippets", "group-add", "Work", "--order", "5"]),
        "Error: resource already exists: snippet group directory already exists: 05_Work\nRun 'foldclip-cli --help' for usage.\n",
        "duplicate group directory"
    );

    let out = fixture.ok(&[
        "snippets",
        "add",
        "Greeting",
        "hello bravo",
        "--group",
        "Work",
        "--order",
        "1",
    ]);
    assert_eq!(out, "Created Snippet: Greeting\n  group: Work (snippets/05_Work)\n  path: snippets/05_Work/01_Greeting.md\n");
    assert!(fixture
        .sync
        .join("snippets/05_Work/01_Greeting.md")
        .is_file());

    assert_eq!(
        fixture.ok(&["snippets", "add", "Loose", "body text", "--order", "2"]),
        "Created Snippet: Loose\n  group: 未分组 (Uncategorized) (__uncategorized__)\n  path: snippets/02_Loose.md\n"
    );
    assert!(
        fixture
            .ok(&["snippets", "add", "ByDir", "by dir", "--group", "05_Work"])
            .contains("  path: snippets/05_Work/"),
        "dir_name selector"
    );
    assert!(
        fixture
            .ok(&[
                "snippets",
                "add",
                "ById",
                "by id",
                "--group",
                "snippets/05_Work"
            ])
            .contains("  path: snippets/05_Work/"),
        "id selector"
    );
    assert_eq!(
        fixture.fails(&["snippets", "add", "X", "x", "--group", "Nope"]),
        "Error: unknown snippet group: Nope (available: snippets/05_Work, __uncategorized__)\nRun 'foldclip-cli --help' for usage.\n"
    );
    assert!(
        fixture
            .fails(&["snippets", "add", "  ", "x"])
            .starts_with("Error: "),
        "blank title"
    );

    let list = fixture.ok(&["snippets", "list"]);
    let mut lines = list.lines();
    assert_eq!(lines.next(), Some("Snippet Groups (2):"));
    assert_eq!(
        lines.next(),
        Some("  [0] Work  (snippets/05_Work)  order=5  enabled=true")
    );
    assert_eq!(
        lines.next(),
        Some("    - Greeting  order=1  snippets/05_Work/01_Greeting.md")
    );
    assert!(
        lines.next().unwrap().starts_with("    - ByDir  order="),
        "{list}"
    );
    assert!(
        lines.next().unwrap().starts_with("    - ById  order="),
        "{list}"
    );
    let uncategorized = lines.next().unwrap();
    assert!(
        uncategorized.starts_with(&format!("  [1] {UNCATEGORIZED}  order="))
            && uncategorized.ends_with("  enabled=true"),
        "{uncategorized}"
    );
    assert_eq!(
        lines.next(),
        Some("    - Loose  order=2  snippets/02_Loose.md")
    );
    assert_eq!(lines.next(), None);
    assert_eq!(
        fixture.ok(&["snippets"]),
        list,
        "`snippets` defaults to `list`"
    );

    let show = fixture.ok(&["snippets", "show", "snippets/05_Work/01_Greeting.md"]);
    assert_eq!(
        show,
        "Title: Greeting\nGroup: Work (snippets/05_Work)\nOrder: 1\nEnabled: true\nPath: snippets/05_Work/01_Greeting.md\n---\nhello bravo\n"
    );
    assert!(fixture
        .fails(&["snippets", "show", "snippets/missing.md"])
        .starts_with("Error: "));
}

// --- path resolution --------------------------------------------------------

#[test]
fn sync_folder_resolution_honours_flag_env_positional_and_default() {
    let home = SandboxHome::new();
    fs::create_dir_all(home.path().join("home")).expect("create home");
    let path = |name: &str| home.path().join(name);
    let (flag, env_folder, positional, cache_dir) =
        (path("flag"), path("env"), path("positional"), path("cache"));
    let cache = utf8(&cache_dir);

    home.ok(
        &[("FOLDCLIP_SYNC_FOLDER", utf8(&env_folder))],
        &with_cache_dir(cache, &["--sync-folder", utf8(&flag), "init"]),
    );
    assert!(
        flag.join("history").is_dir() && !env_folder.exists(),
        "--sync-folder beats the env var"
    );

    home.ok(
        &[("FOLDCLIP_SYNC_FOLDER", utf8(&env_folder))],
        &with_cache_dir(cache, &["init"]),
    );
    assert!(
        env_folder.join("history").is_dir(),
        "env var applies when no explicit path"
    );

    home.ok(
        &[("FOLDCLIP_SYNC_FOLDER", utf8(&env_folder))],
        &with_cache_dir(cache, &["init", utf8(&positional)]),
    );
    assert!(
        positional.join("history").is_dir(),
        "positional path beats the env var"
    );

    let err = home.fails(
        &[],
        &with_cache_dir(
            cache,
            &["--sync-folder", utf8(&flag), "init", utf8(&positional)],
        ),
    );
    assert!(
        err.contains(&format!(
            "Error: conflicting sync folder paths: --sync-folder {} vs positional {}\n",
            flag.display(),
            positional.display()
        )),
        "{err}"
    );

    home.ok(&[], &with_cache_dir(cache, &["init"]));
    assert!(
        home.path().join("home/.config/foldclip/history").is_dir(),
        "default is $HOME/.config/foldclip"
    );
}

#[test]
fn cache_dir_defaults_outside_sync_folder_and_honours_overrides() {
    let home = SandboxHome::new();
    fs::create_dir_all(home.path().join("home")).expect("create home");
    let sync = home.path().join("sync");
    let cache_root = home.default_cache_root().join("foldclip-cli");

    home.ok(&[], &["init", utf8(&sync)]);
    let entries: Vec<PathBuf> = fs::read_dir(&cache_root)
        .expect("default cache root")
        .map(|entry| entry.expect("dir entry").path())
        .collect();
    assert_eq!(entries.len(), 1, "one cache per Sync Folder");
    let digest = entries[0]
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert!(digest.len() == 16 && is_lowercase_hex(&digest), "{digest}");
    assert!(entries[0].join("index.db").is_file());
    assert!(
        !entries[0].starts_with(&sync),
        "default Local Cache never sits inside the Sync Folder"
    );

    let env_cache = home.path().join("env-cache");
    let out = home.ok(
        &[("FOLDCLIP_CACHE_DIR", utf8(&env_cache))],
        &["init", utf8(&sync)],
    );
    assert!(
        out.contains(&format!("Local Cache: {}\n", env_cache.display())),
        "{out}"
    );
    assert!(env_cache.join("index.db").is_file());

    let flag_cache = home.path().join("flag-cache");
    home.ok(
        &[("FOLDCLIP_CACHE_DIR", utf8(&env_cache))],
        &["--cache-dir", utf8(&flag_cache), "init", utf8(&sync)],
    );
    assert!(
        flag_cache.join("index.db").is_file(),
        "--cache-dir beats the env var"
    );

    let nested = sync.join("nested-cache");
    let err = home.fails(&[], &["--cache-dir", utf8(&nested), "init", utf8(&sync)]);
    assert!(
        err.contains("local cache directory must not be inside the sync folder"),
        "{err}"
    );
}

#[test]
fn relative_and_absolute_sync_folder_spellings_share_one_cache() {
    let home = SandboxHome::new();
    fs::create_dir_all(home.path().join("home")).expect("create home");
    let sync = home.path().join("sync");
    home.ok(&[], &["init", utf8(&sync)]);

    let current = std::env::current_dir().expect("cwd");
    std::env::set_current_dir(home.path()).expect("chdir");
    let relative = home.run(&[], &["stats", "sync"]);
    std::env::set_current_dir(current).expect("restore cwd");
    success(relative);
    let entries = fs::read_dir(home.default_cache_root().join("foldclip-cli"))
        .expect("cache root")
        .count();
    assert_eq!(
        entries, 1,
        "relative and absolute spellings reuse the hashed cache"
    );
}

// --- invariants & errors ----------------------------------------------------

#[test]
fn sync_folder_stays_pure_across_the_full_lifecycle() {
    let fixture = Fixture::initialized();
    // 写入 + 去重
    let first = fixture.ok(&["add", "text", "purity clip"]);
    assert!(written_path(&first).starts_with("history/"));
    let dedup = fixture.ok(&["add", "text", "purity clip"]);
    assert!(
        dedup.contains("  deduplicated: removed 1 duplicate(s)\n"),
        "{dedup}"
    );
    let clip = written_path(&dedup);
    let png = fixture.write_aux_file("dot.png", PNG_1X1);
    fixture.ok(&["add", "image", &png]);
    // 置顶 / 取消置顶
    let pinned_path = fixture.moved(&["pin", clip]);
    fixture.ok(&["unpin", &pinned_path]);
    // 手工放入外部文件，增量 Reconcile 两轮（新增、unchanged）
    let external = "history/2026-01-02/030405000_deadbeef.txt";
    fixture.write_sync_file(external, b"external clip alpha");
    let out = fixture.ok(&["reconcile"]);
    assert!(
        out.contains("  Clips: added=1 updated=0 removed=0 unchanged=2\n"),
        "{out}"
    );
    let out = fixture.ok(&["reconcile"]);
    assert!(
        out.contains("  Clips: added=0 updated=0 removed=0 unchanged=3\n"),
        "{out}"
    );
    // 搜索 + 片段读取
    let search = fixture.ok(&["search", "purity"]);
    assert!(search.contains("Clips (1):\n"), "{search}");
    fixture.ok(&["snippets", "group-add", "Work"]);
    let added = fixture.ok(&["snippets", "add", "Greeting", "hi", "--group", "Work"]);
    let snippet_path = added
        .lines()
        .find_map(|line| line.strip_prefix("  path: "))
        .unwrap_or_else(|| panic!("no path in snippet add output:\n{added}"));
    let show = fixture.ok(&["snippets", "show", snippet_path]);
    assert!(
        show.contains("Title: Greeting\n") && show.ends_with("---\nhi\n"),
        "{show}"
    );
    for args in [
        &["list"][..],
        &["search", "purity"][..],
        &["snippets", "list"][..],
        &["reconcile", "--full"][..],
        &["stats"][..],
        &["config"][..],
    ] {
        fixture.ok(args);
    }
    let files = files_under(&fixture.sync);
    assert!(
        files.iter().all(|file| {
            !file.contains("index.db")
                && !file.ends_with("-wal")
                && !file.ends_with("-shm")
                && !file.contains(".meta.toml")
        }),
        "{files:?}"
    );
    assert_eq!(
        top_level_entries(&fixture.sync),
        [".gitignore", "history", "pinned", "snippets"]
    );
    assert!(fixture.cache.join("index.db").is_file());
}

#[test]
fn errors_exit_nonzero_with_actionable_messages() {
    let fixture = Fixture::new();
    let help = fixture.run(&["--help"]);
    assert!(help.status.success());
    assert!(stdout(&help).contains("USAGE:\n    foldclip-cli [OPTIONS] <COMMAND> [ARGS]\n"));
    assert!(stdout(&help).contains("COMMANDS:\n"));
    assert!(fixture.run(&["help"]).status.success());

    assert_eq!(
        fixture.fails(&[]),
        "Error: missing command\nRun 'foldclip-cli --help' for usage.\n"
    );
    assert_eq!(
        fixture.fails(&["nope"]),
        "Error: unknown command: nope\nRun 'foldclip-cli --help' for usage.\n"
    );
    assert!(fixture
        .fails(&["--sync-folder"])
        .contains("--sync-folder requires a value"));
    assert!(fixture
        .fails(&["stats", "--bogus"])
        .contains("unknown option: --bogus"));
    assert!(fixture
        .fails(&["stats"])
        .contains("sync folder does not exist or is not a directory"));
    assert!(fixture
        .fails(&["init", "a", "b"])
        .starts_with("Error: usage: foldclip-cli init [sync-folder]"));
    assert!(fixture
        .fails(&["add", "text"])
        .starts_with("Error: usage: foldclip-cli add text <text> [sync-folder]"));
    assert!(fixture
        .fails(&["add", "video", "x"])
        .starts_with("Error: unknown add kind: video"));
    assert!(fixture
        .fails(&["list", "--expand", "x"])
        .contains("--expand expects a number, got x"));
    assert!(fixture
        .fails(&["search", "q", "--scope", "nope"])
        .contains("--scope expects clips, snippets, or all, got nope"));
    assert!(fixture
        .fails(&["snippets", "rename", "x"])
        .starts_with("Error: unknown snippets subcommand: rename"));
}

#[test]
fn snippets_update_and_delete_cover_snippet_and_group_crud() {
    let fixture = Fixture::initialized();
    fixture.ok(&["snippets", "group-add", "Work", "--order", "5"]);
    let created = fixture.ok(&[
        "snippets",
        "add",
        "Greeting",
        "hello bravo",
        "--group",
        "Work",
        "--order",
        "1",
    ]);
    let path = field(&created, "path").to_owned();
    assert_eq!(path, "snippets/05_Work/01_Greeting.md");

    let updated = fixture.ok(&[
        "snippets",
        "update",
        &path,
        "--title",
        "Hello",
        "--body",
        "hello charlie",
        "--order",
        "7",
        "--enabled",
        "false",
    ]);
    // The title change renames the file: the new order rides along as the `07_` prefix.
    let ordered = "snippets/05_Work/07_Hello.md";
    assert_eq!(
        updated,
        format!("Updated Snippet: Hello\n  group: Work (snippets/05_Work)\n  path: {ordered}\n")
    );
    assert!(!fixture.sync.join(&path).exists());
    assert_eq!(
        fixture.ok(&["snippets", "show", ordered]),
        format!(
            "Title: Hello\nGroup: Work (snippets/05_Work)\nOrder: 7\nEnabled: false\nPath: {ordered}\n---\nhello charlie\n"
        )
    );
    assert_eq!(
        fixture.ok(&["search", "charlie", "--scope", "snippets"]),
        "Search \"charlie\" (scope: snippets, limit: 50):\nSnippets (0):\n  (none)\n",
        "disabled snippets stay out of search"
    );

    fixture.ok(&["snippets", "update", ordered, "--enabled", "true"]);
    let found = fixture.ok(&["search", "charlie", "--scope", "snippets"]);
    assert!(found.contains("Snippets (1):"), "{found}");

    assert!(fixture
        .fails(&[
            "snippets",
            "update",
            ordered,
            "--order",
            "3",
            "--clear-order"
        ])
        .contains("mutually exclusive"));
    assert!(fixture
        .fails(&["snippets", "update", ordered, "--enabled", "maybe"])
        .contains("--enabled expects true or false"));

    let cleared = fixture.ok(&["snippets", "update", ordered, "--clear-order"]);
    let renamed = field(&cleared, "path").to_owned();
    assert_eq!(renamed, "snippets/05_Work/Hello.md");
    assert!(fixture.sync.join(&renamed).is_file());
    assert!(!fixture.sync.join(ordered).exists());
    assert!(fixture
        .ok(&["snippets", "show", &renamed])
        .contains("Order: 2147483647"));

    assert_eq!(
        fixture.ok(&["snippets", "delete", &renamed]),
        format!("Deleted Snippet: {renamed}\n")
    );
    assert!(!fixture.sync.join(&renamed).exists());
    assert!(fixture
        .fails(&["snippets", "show", &renamed])
        .starts_with("Error: "));

    assert_eq!(
        fixture.ok(&[
            "snippets",
            "group-update",
            "Work",
            "--name",
            "Renamed",
            "--order",
            "9",
            "--enabled",
            "false",
        ]),
        "Updated Snippet Group: Renamed\n  id: snippets/05_Work\n"
    );
    let list = fixture.ok(&["snippets", "list"]);
    assert!(
        list.contains("  [0] Renamed  (snippets/05_Work)  order=9  enabled=false"),
        "{list}"
    );
    assert!(fixture
        .fails(&["snippets", "group-update", "Nope", "--name", "X"])
        .starts_with("Error: unknown snippet group: Nope (available: snippets/05_Work"));

    assert_eq!(
        fixture.ok(&["snippets", "group-delete", "Renamed"]),
        "Deleted Snippet Group: snippets/05_Work\n"
    );
    assert!(!fixture.sync.join("snippets/05_Work").exists());
    assert_eq!(
        fixture.ok(&["snippets", "list"]),
        "Snippet Groups (0):\n  (none)\n"
    );
}

#[test]
fn snippets_default_subcommand_accepts_sync_folder_and_group_add_reconciles_cache() {
    let fixture = Fixture::initialized();
    assert_eq!(
        fixture.ok(&["snippets", fixture.sync_str()]),
        "Snippet Groups (0):\n  (none)\n"
    );
    assert_eq!(
        fixture.ok(&["--", "snippets", fixture.sync_str()]),
        "Snippet Groups (0):\n  (none)\n"
    );

    fixture.ok(&["snippets", "group-add", "Work", "--order", "5"]);
    let folder = foldclip_core::SyncFolder::open(&fixture.sync).expect("open sync folder");
    let cache = foldclip_core::LocalCache::open(&folder, &fixture.cache).expect("open local cache");
    let groups = cache
        .query_enabled_snippet_groups()
        .expect("query snippet groups");
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].id, "snippets/05_Work");
    assert_eq!(groups[0].name, "Work");
}

#[test]
fn snippets_group_selector_prefers_id_then_dir_name_then_display_name() {
    let fixture = Fixture::initialized();
    fixture.ok(&["snippets", "group-add", "Work", "--order", "5"]);
    fixture.ok(&["snippets", "group-add", "Alias", "--order", "1"]);

    // `Alias` sorts before `Work` by order; its display name collides with `Work`'s dir_name.
    fixture.ok(&["snippets", "group-update", "Alias", "--name", "05_Work"]);
    let by_dir = fixture.ok(&["snippets", "add", "ByDir", "by dir", "--group", "05_Work"]);
    assert!(
        by_dir.contains("path: snippets/05_Work/"),
        "dir_name must beat display name: {by_dir}"
    );

    // Display name collides with `Work`'s id.
    fixture.ok(&[
        "snippets",
        "group-update",
        "01_Alias",
        "--name",
        "snippets/05_Work",
    ]);
    let by_id = fixture.ok(&[
        "snippets",
        "add",
        "ById",
        "by id",
        "--group",
        "snippets/05_Work",
    ]);
    assert!(
        by_id.contains("path: snippets/05_Work/"),
        "id must beat display name: {by_id}"
    );

    fixture.ok(&[
        "snippets",
        "group-update",
        "01_Alias",
        "--name",
        "Label Only",
    ]);
    let by_name = fixture.ok(&[
        "snippets",
        "add",
        "ByName",
        "by name",
        "--group",
        "Label Only",
    ]);
    assert!(
        by_name.contains("path: snippets/01_Alias/"),
        "display name fallback: {by_name}"
    );
}

#[test]
fn empty_sync_folder_commands_print_zeroed_outputs() {
    let fixture = Fixture::initialized();
    assert_eq!(
        fixture.ok(&["stats"]),
        format!(
            "Sync Folder: {}\nHistory Clips: 0\nPinned Clips: 0\nSnippet Groups: 0\nSnippets: 0\nTotal Bytes: 0\n",
            fixture.sync_str()
        )
    );
    assert_eq!(
        fixture.ok(&["search", "anything"]),
        "Search \"anything\" (scope: all, limit: 50):\nClips (0):\n  (none)\nSnippets (0):\n  (none)\n"
    );
    assert_eq!(
        fixture.ok(&["snippets", "list"]),
        "Snippet Groups (0):\n  (none)\n"
    );
    assert_eq!(
        fixture.ok(&["snippets", fixture.sync_str()]),
        "Snippet Groups (0):\n  (none)\n"
    );
    assert_eq!(
        fixture.ok(&["reconcile"]),
        format!(
            "Reconcile (incremental): {}\n  Clips: added=0 updated=0 removed=0 unchanged=0\n  Snippets: added=0 updated=0 removed=0 unchanged=0\n  Warnings: 0\n",
            fixture.sync_str()
        )
    );
    assert_eq!(
        fixture.fails(&["list", "--expand", "0"]),
        "Error: fold group index 0 does not exist (0 fold group(s); valid range 0..0)\nRun 'foldclip-cli --help' for usage.\n"
    );
}

#[test]
fn missing_home_without_overrides_fails_with_actionable_error() {
    let mut command = clean_command(&[], &["list"]);
    command
        .env_remove("HOME")
        .env_remove("USERPROFILE")
        .env_remove("XDG_CACHE_HOME")
        .env_remove("LOCALAPPDATA");
    let err = failure(command.output().expect("spawn foldclip-cli"));
    assert!(
        err.contains("HOME environment variable is not set"),
        "{err}"
    );
}
