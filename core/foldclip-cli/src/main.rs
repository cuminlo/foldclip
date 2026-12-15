//! Command-line verification harness for `foldclip-core`.
//!
//! Every command targets a `Sync Folder` resolved in priority order from `--sync-folder`, the
//! positional `[sync-folder]` argument, `FOLDCLIP_SYNC_FOLDER`, and finally the platform default.
//! The `Local Cache` always lives outside the `Sync Folder` (see [`resolve_cache_dir`]).

mod commands;

use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::process;

use foldclip_core::{blake3_hex, resolve_sync_folder_path, SearchOptions, SearchScope};

/// Environment variable overriding the default `Local Cache` directory.
const CACHE_DIR_ENV_VAR: &str = "FOLDCLIP_CACHE_DIR";

const USAGE: &str = "\
foldclip-cli - Foldclip Sync Folder CLI and end-to-end verification harness

USAGE:
    foldclip-cli [OPTIONS] <COMMAND> [ARGS]

OPTIONS:
    -s, --sync-folder <PATH>  Sync Folder root (overrides the positional path, FOLDCLIP_SYNC_FOLDER,
                              and the default $HOME/.config/foldclip)
        --cache-dir <PATH>    Local Cache directory outside the Sync Folder
                              (overrides FOLDCLIP_CACHE_DIR and the platform cache directory)
    -h, --help                Print this help message

COMMANDS:
    init [sync-folder]                            Create history/, pinned/, snippets/, and .gitignore
    config [sync-folder]                          Print the effective config.toml values
    add text <text> [sync-folder]                 Write a plain-text History Clip (deduplicated)
    add file <file-path> [sync-folder]            Write a History Clip from a UTF-8 text file
    add image <image-path> [sync-folder]          Write an image History Clip (PNG/JPEG/WebP/GIF)
    pin <relative-path> [sync-folder]             Move a History Clip into pinned/
    unpin <relative-path> [sync-folder]           Move a Pinned Clip back into history/
    list [sync-folder] [--expand <group-index>]   List Pinned Clips, visible History Clips, and
                                                  Fold Groups (optionally expand one group)
    search <query> [sync-folder]
                  [--scope <clips|snippets|all>] [--limit <n>]
                                                  Search Clips and/or Snippets in Local Cache
    snippets [list] [sync-folder]                 List Snippet Groups and Snippets
    snippets show <relative-path> [sync-folder]   Print a Snippet's metadata and body
    snippets group-add <name> [sync-folder] [--order <n>]
                                                  Create a Snippet Group under snippets/
    snippets add <title> <body> [sync-folder] [--group <group>] [--order <n>]
                                                  Create a Snippet (uncategorized by default)
    reconcile [sync-folder] [--full]              Reconcile Local Cache incrementally (or from
                                                  scratch with --full) and print the report
    stats [sync-folder]                           Print Clip/Snippet counts and total bytes
    help                                          Print this help message

PATH RESOLUTION:
    Sync Folder:  --sync-folder > positional [sync-folder] > FOLDCLIP_SYNC_FOLDER > $HOME/.config/foldclip
    Local Cache:  --cache-dir > FOLDCLIP_CACHE_DIR > <user cache dir>/foldclip-cli/<sync-folder-hash>";

fn main() {
    let args: Vec<OsString> = env::args_os().skip(1).collect();
    if let Err(err) = run(&args) {
        eprintln!("Error: {err}");
        eprintln!("Run 'foldclip-cli --help' for usage.");
        process::exit(1);
    }
}

/// Parses `args` (excluding the program name) and executes the requested command.
/// Returns `Ok(())` after printing usage when help was requested.
fn run(args: &[OsString]) -> Result<(), String> {
    let Some(parsed) = parse_args(args)? else {
        println!("{USAGE}");
        return Ok(());
    };
    let sync_folder = resolve_sync_folder(
        parsed.sync_folder_flag.as_deref(),
        parsed.sync_folder_positional.as_deref(),
    )?;
    commands::execute(parsed.command, &sync_folder, parsed.cache_dir.as_deref())
}

/// Fully parsed command line: the command, its positional `[sync-folder]`, and global overrides.
#[derive(Debug, PartialEq, Eq)]
struct ParsedArgs {
    command: Command,
    sync_folder_positional: Option<PathBuf>,
    sync_folder_flag: Option<PathBuf>,
    cache_dir: Option<PathBuf>,
}

/// Commands supported by the CLI. The `Sync Folder` is carried outside the command.
#[derive(Debug, PartialEq, Eq)]
enum Command {
    Init,
    Config,
    AddText {
        text: String,
    },
    AddFile {
        file_path: PathBuf,
    },
    AddImage {
        image_path: PathBuf,
    },
    Pin {
        relative_path: PathBuf,
    },
    Unpin {
        relative_path: PathBuf,
    },
    List {
        expand: Option<usize>,
    },
    Search {
        query: String,
        scope: SearchScope,
        limit: usize,
    },
    SnippetsList,
    SnippetsShow {
        relative_path: PathBuf,
    },
    SnippetsGroupAdd {
        name: String,
        order: Option<i32>,
    },
    SnippetsAdd {
        title: String,
        body: String,
        group: Option<String>,
        order: Option<i32>,
    },
    Reconcile {
        full: bool,
    },
    Stats,
}

/// Parses command-line arguments. Returns `Ok(None)` when help was requested.
fn parse_args(args: &[OsString]) -> Result<Option<ParsedArgs>, String> {
    let mut sync_folder_flag = None;
    let mut cache_dir = None;
    let mut help = false;
    // Global flags may appear anywhere; unknown flags pass through to the command-specific pass.
    // Tokens after `--` are literals: the boundary is re-inserted so the command pass honours it.
    let (flag_region, literals) = split_at_double_dash(args);
    let mut rest = split_tokens(flag_region, GLOBAL_FLAGS, false, |kind, value| {
        match kind {
            GlobalFlag::SyncFolder => {
                sync_folder_flag = Some(PathBuf::from(required_value(value, "--sync-folder")?));
            }
            GlobalFlag::CacheDir => {
                cache_dir = Some(PathBuf::from(required_value(value, "--cache-dir")?));
            }
            GlobalFlag::Help => help = true,
        }
        Ok(())
    })?;
    if !literals.is_empty() {
        rest.push(OsString::from("--"));
        rest.extend_from_slice(literals);
    }
    if help {
        return Ok(None);
    }

    let Some(name) = rest.first().and_then(|token| token.to_str()) else {
        return Err("missing command".to_owned());
    };
    let tokens = rest.get(1..).unwrap_or(&[]);
    let (command, sync_folder_positional) = match name {
        "help" => return Ok(None),
        "init" => (Command::Init, sync_only(tokens, "init")?),
        "config" => (Command::Config, sync_only(tokens, "config")?),
        "stats" => (Command::Stats, sync_only(tokens, "stats")?),
        "add" => parse_add(tokens)?,
        "pin" => {
            let (values, sync) = positionals(
                tokens,
                NO_FLAGS,
                "pin <relative-path> [sync-folder]",
                1,
                ignore_flags,
            )?;
            (
                Command::Pin {
                    relative_path: PathBuf::from(&values[0]),
                },
                sync,
            )
        }
        "unpin" => {
            let (values, sync) = positionals(
                tokens,
                NO_FLAGS,
                "unpin <relative-path> [sync-folder]",
                1,
                ignore_flags,
            )?;
            (
                Command::Unpin {
                    relative_path: PathBuf::from(&values[0]),
                },
                sync,
            )
        }
        "list" => {
            let mut expand = None;
            let (_, sync) = positionals(
                tokens,
                LIST_FLAGS,
                "list [sync-folder] [--expand <group-index>]",
                0,
                |kind, value| {
                    if let CommandFlag::Expand = kind {
                        expand = Some(parse_number(
                            required_value(value, "--expand")?,
                            "--expand",
                        )?);
                    }
                    Ok(())
                },
            )?;
            (Command::List { expand }, sync)
        }
        "search" => {
            let mut scope = SearchScope::ClipsAndSnippets;
            let mut limit = SearchOptions::default().limit;
            let (values, sync) = positionals(
                tokens,
                SEARCH_FLAGS,
                "search <query> [sync-folder] [--scope <clips|snippets|all>] [--limit <n>]",
                1,
                |kind, value| {
                    match kind {
                        CommandFlag::Scope => {
                            scope = parse_scope(required_value(value, "--scope")?)?
                        }
                        CommandFlag::Limit => {
                            limit = parse_number(required_value(value, "--limit")?, "--limit")?;
                        }
                        _ => {}
                    }
                    Ok(())
                },
            )?;
            (
                Command::Search {
                    query: utf8(&values[0], "search <query>")?,
                    scope,
                    limit,
                },
                sync,
            )
        }
        "snippets" => parse_snippets(tokens)?,
        "reconcile" => {
            let mut full = false;
            let (_, sync) = positionals(
                tokens,
                RECONCILE_FLAGS,
                "reconcile [sync-folder] [--full]",
                0,
                |kind, _| {
                    if let CommandFlag::Full = kind {
                        full = true;
                    }
                    Ok(())
                },
            )?;
            (Command::Reconcile { full }, sync)
        }
        other => return Err(format!("unknown command: {other}")),
    };

    Ok(Some(ParsedArgs {
        command,
        sync_folder_positional,
        sync_folder_flag,
        cache_dir,
    }))
}

/// A recognized flag: long name, optional short alias, whether it consumes a value, and the
/// typed token reported to the caller when the flag appears.
struct FlagSpec<F> {
    long: &'static str,
    short: Option<&'static str>,
    takes_value: bool,
    kind: F,
}

const fn flag<F>(long: &'static str, takes_value: bool, kind: F) -> FlagSpec<F> {
    FlagSpec {
        long,
        short: None,
        takes_value,
        kind,
    }
}

#[derive(Clone, Copy)]
enum GlobalFlag {
    SyncFolder,
    CacheDir,
    Help,
}

const GLOBAL_FLAGS: &[FlagSpec<GlobalFlag>] = &[
    FlagSpec {
        long: "--sync-folder",
        short: Some("-s"),
        takes_value: true,
        kind: GlobalFlag::SyncFolder,
    },
    FlagSpec {
        long: "--cache-dir",
        short: None,
        takes_value: true,
        kind: GlobalFlag::CacheDir,
    },
    FlagSpec {
        long: "--help",
        short: Some("-h"),
        takes_value: false,
        kind: GlobalFlag::Help,
    },
];

#[derive(Clone, Copy)]
enum CommandFlag {
    Expand,
    Scope,
    Limit,
    Order,
    Group,
    Full,
}

const NO_FLAGS: &[FlagSpec<CommandFlag>] = &[];
const LIST_FLAGS: &[FlagSpec<CommandFlag>] = &[flag("--expand", true, CommandFlag::Expand)];
const SEARCH_FLAGS: &[FlagSpec<CommandFlag>] = &[
    flag("--scope", true, CommandFlag::Scope),
    flag("--limit", true, CommandFlag::Limit),
];
const ORDER_FLAGS: &[FlagSpec<CommandFlag>] = &[flag("--order", true, CommandFlag::Order)];
const SNIPPET_ADD_FLAGS: &[FlagSpec<CommandFlag>] = &[
    flag("--group", true, CommandFlag::Group),
    flag("--order", true, CommandFlag::Order),
];
const RECONCILE_FLAGS: &[FlagSpec<CommandFlag>] = &[flag("--full", false, CommandFlag::Full)];

/// Splits `tokens` at the first bare `--` into the flag region and the literal arguments after it.
fn split_at_double_dash(tokens: &[OsString]) -> (&[OsString], &[OsString]) {
    match tokens.iter().position(|token| token == "--") {
        Some(boundary) => (&tokens[..boundary], &tokens[boundary + 1..]),
        None => (tokens, &[]),
    }
}

/// Splits `tokens` into positional arguments, dispatching every recognized flag to `on_flag`
/// with its value (`None` for boolean flags). Unknown flags are rejected when `strict` and
/// otherwise passed through untouched for a later command-specific pass. A bare `--` ends flag
/// parsing: it is consumed and every later token becomes a positional argument.
fn split_tokens<F: Copy>(
    tokens: &[OsString],
    flags: &[FlagSpec<F>],
    strict: bool,
    mut on_flag: impl FnMut(F, Option<&OsStr>) -> Result<(), String>,
) -> Result<Vec<OsString>, String> {
    let mut positionals = Vec::with_capacity(tokens.len());
    let mut index = 0;
    while let Some(token) = tokens.get(index) {
        index += 1;
        if token == "--" {
            positionals.extend_from_slice(&tokens[index..]);
            break;
        }
        let Some((name, inline)) = split_flag(token.as_os_str()) else {
            positionals.push(token.clone());
            continue;
        };
        let Some(spec) = flags
            .iter()
            .find(|spec| spec.long == name || spec.short == Some(name))
        else {
            if strict {
                return Err(format!("unknown option: {name}"));
            }
            positionals.push(token.clone());
            continue;
        };
        let value = if spec.takes_value {
            Some(flag_value(tokens, &mut index, name, inline)?)
        } else {
            if inline.is_some() {
                return Err(format!("{name} does not take a value"));
            }
            None
        };
        on_flag(spec.kind, value)?;
    }
    Ok(positionals)
}

/// Splits `--name`, `--name=value`, or a short `-s` into `(name, inline value)`. Anything else is
/// a positional argument (including `-`, negative numbers, and non-UTF-8 tokens).
fn split_flag(token: &OsStr) -> Option<(&str, Option<&OsStr>)> {
    let text = token.to_str()?;
    if !text.starts_with('-') || text.len() < 2 {
        return None;
    }
    match text.split_once('=') {
        Some((name, value)) => Some((name, Some(OsStr::new(value)))),
        None => Some((text, None)),
    }
}

/// Returns the inline value or consumes the next token as the value of `name`.
fn flag_value<'a>(
    tokens: &'a [OsString],
    index: &mut usize,
    name: &str,
    inline: Option<&'a OsStr>,
) -> Result<&'a OsStr, String> {
    if let Some(value) = inline {
        return Ok(value);
    }
    let Some(value) = tokens.get(*index) else {
        return Err(format!("{name} requires a value"));
    };
    *index += 1;
    Ok(value.as_os_str())
}

fn required_value<'a>(value: Option<&'a OsStr>, name: &str) -> Result<&'a OsStr, String> {
    value.ok_or_else(|| format!("{name} requires a value"))
}

fn utf8(value: &OsStr, what: &str) -> Result<String, String> {
    value
        .to_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("{what} must be valid UTF-8"))
}

fn parse_number<T: std::str::FromStr>(value: &OsStr, name: &str) -> Result<T, String> {
    value
        .to_str()
        .and_then(|text| text.parse().ok())
        .ok_or_else(|| format!("{name} expects a number, got {}", value.to_string_lossy()))
}

fn parse_scope(value: &OsStr) -> Result<SearchScope, String> {
    match value.to_str() {
        Some("clips") => Ok(SearchScope::ClipsOnly),
        Some("snippets") => Ok(SearchScope::SnippetsOnly),
        Some("all") => Ok(SearchScope::ClipsAndSnippets),
        _ => Err(format!(
            "--scope expects clips, snippets, or all, got {}",
            value.to_string_lossy()
        )),
    }
}

fn ignore_flags(_: CommandFlag, _: Option<&OsStr>) -> Result<(), String> {
    Ok(())
}

/// Parses `tokens` (after the command name) into exactly `required` leading positional values
/// plus an optional trailing `[sync-folder]` path, dispatching `flags` to `on_flag`.
fn positionals(
    tokens: &[OsString],
    flags: &[FlagSpec<CommandFlag>],
    usage: &str,
    required: usize,
    on_flag: impl FnMut(CommandFlag, Option<&OsStr>) -> Result<(), String>,
) -> Result<(Vec<OsString>, Option<PathBuf>), String> {
    let mut values = split_tokens(tokens, flags, true, on_flag)?;
    if values.len() < required || values.len() > required + 1 {
        return Err(format!("usage: foldclip-cli {usage}"));
    }
    let sync_folder = values.get(required).cloned().map(PathBuf::from);
    values.truncate(required);
    Ok((values, sync_folder))
}

/// Parses commands that only accept an optional `[sync-folder]`.
fn sync_only(tokens: &[OsString], command: &str) -> Result<Option<PathBuf>, String> {
    positionals(
        tokens,
        NO_FLAGS,
        &format!("{command} [sync-folder]"),
        0,
        ignore_flags,
    )
    .map(|(_, sync_folder)| sync_folder)
}

fn parse_add(tokens: &[OsString]) -> Result<(Command, Option<PathBuf>), String> {
    let Some(kind) = tokens.first().and_then(|token| token.to_str()) else {
        return Err("usage: foldclip-cli add <text|file|image> <value> [sync-folder]".to_owned());
    };
    let rest = tokens.get(1..).unwrap_or(&[]);
    match kind {
        "text" => {
            let (values, sync) = positionals(
                rest,
                NO_FLAGS,
                "add text <text> [sync-folder]",
                1,
                ignore_flags,
            )?;
            Ok((
                Command::AddText {
                    text: utf8(&values[0], "add text <text>")?,
                },
                sync,
            ))
        }
        "file" => {
            let (values, sync) = positionals(
                rest,
                NO_FLAGS,
                "add file <file-path> [sync-folder]",
                1,
                ignore_flags,
            )?;
            Ok((
                Command::AddFile {
                    file_path: PathBuf::from(&values[0]),
                },
                sync,
            ))
        }
        "image" => {
            let (values, sync) = positionals(
                rest,
                NO_FLAGS,
                "add image <image-path> [sync-folder]",
                1,
                ignore_flags,
            )?;
            Ok((
                Command::AddImage {
                    image_path: PathBuf::from(&values[0]),
                },
                sync,
            ))
        }
        other => Err(format!(
            "unknown add kind: {other} (expected text, file, or image)"
        )),
    }
}

fn parse_snippets(tokens: &[OsString]) -> Result<(Command, Option<PathBuf>), String> {
    let sub = tokens.first().and_then(|token| token.to_str());
    let rest = tokens.get(1..).unwrap_or(&[]);
    match sub {
        None | Some("list") => {
            sync_only(rest, "snippets list").map(|sync| (Command::SnippetsList, sync))
        }
        Some("show") => {
            let (values, sync) = positionals(
                rest,
                NO_FLAGS,
                "snippets show <relative-path> [sync-folder]",
                1,
                ignore_flags,
            )?;
            Ok((
                Command::SnippetsShow {
                    relative_path: PathBuf::from(&values[0]),
                },
                sync,
            ))
        }
        Some("group-add") => {
            let mut order = None;
            let (values, sync) = positionals(
                rest,
                ORDER_FLAGS,
                "snippets group-add <name> [sync-folder] [--order <n>]",
                1,
                |kind, value| {
                    if let CommandFlag::Order = kind {
                        order = Some(parse_number(required_value(value, "--order")?, "--order")?);
                    }
                    Ok(())
                },
            )?;
            Ok((
                Command::SnippetsGroupAdd {
                    name: utf8(&values[0], "snippets group-add <name>")?,
                    order,
                },
                sync,
            ))
        }
        Some("add") => {
            let mut group = None;
            let mut order = None;
            let (values, sync) = positionals(
                rest,
                SNIPPET_ADD_FLAGS,
                "snippets add <title> <body> [sync-folder] [--group <group>] [--order <n>]",
                2,
                |kind, value| {
                    match kind {
                        CommandFlag::Group => {
                            group = Some(utf8(required_value(value, "--group")?, "--group")?)
                        }
                        CommandFlag::Order => {
                            order =
                                Some(parse_number(required_value(value, "--order")?, "--order")?);
                        }
                        _ => {}
                    }
                    Ok(())
                },
            )?;
            Ok((
                Command::SnippetsAdd {
                    title: utf8(&values[0], "snippets add <title>")?,
                    body: utf8(&values[1], "snippets add <body>")?,
                    group,
                    order,
                },
                sync,
            ))
        }
        Some(other) => Err(format!(
            "unknown snippets subcommand: {other} (expected list, show, group-add, or add)"
        )),
    }
}

/// Resolves the effective `Sync Folder`: `--sync-folder` and the positional path must agree
/// when both are given, then [`resolve_sync_folder_path`] applies the env/default fallback chain.
fn resolve_sync_folder(flag: Option<&Path>, positional: Option<&Path>) -> Result<PathBuf, String> {
    if let (Some(flag), Some(positional)) = (flag, positional) {
        if flag != positional {
            return Err(format!(
                "conflicting sync folder paths: --sync-folder {} vs positional {}",
                flag.display(),
                positional.display()
            ));
        }
    }
    resolve_sync_folder_path(flag.or(positional)).map_err(|err| err.to_string())
}

/// Resolves the `Local Cache` directory: `--cache-dir`, then `FOLDCLIP_CACHE_DIR`, then a
/// per-`Sync Folder` directory under the platform user cache root keyed by a BLAKE3 digest of the
/// canonical `Sync Folder` path (so relative and absolute spellings share one cache).
fn resolve_cache_dir(override_dir: Option<&Path>, sync_folder: &Path) -> Result<PathBuf, String> {
    let env_override = env::var_os(CACHE_DIR_ENV_VAR).filter(|value| !value.is_empty());
    cache_dir_from(override_dir, env_override.as_deref(), sync_folder)
}

fn cache_dir_from(
    override_dir: Option<&Path>,
    env_override: Option<&OsStr>,
    sync_folder: &Path,
) -> Result<PathBuf, String> {
    if let Some(dir) = override_dir.filter(|dir| !dir.as_os_str().is_empty()) {
        return Ok(dir.to_path_buf());
    }
    if let Some(dir) = env_override.filter(|dir| !dir.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    let root = platform_cache_root().ok_or_else(|| {
        format!(
            "cannot resolve a user cache directory; set {CACHE_DIR_ENV_VAR} or pass --cache-dir"
        )
    })?;
    let canonical = fs::canonicalize(sync_folder).unwrap_or_else(|_| sync_folder.to_path_buf());
    let digest = blake3_hex(canonical.to_string_lossy().as_bytes());
    Ok(root.join("foldclip-cli").join(&digest[..16]))
}

fn platform_cache_root() -> Option<PathBuf> {
    let non_empty = |name: &str| env::var_os(name).filter(|value| !value.is_empty());
    if cfg!(target_os = "macos") {
        return non_empty("HOME").map(|home| PathBuf::from(home).join("Library").join("Caches"));
    }
    if cfg!(target_os = "windows") {
        return non_empty("LOCALAPPDATA").map(PathBuf::from);
    }
    non_empty("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| non_empty("HOME").map(|home| PathBuf::from(home).join(".cache")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    fn parse(values: &[&str]) -> ParsedArgs {
        parse_args(&args(values))
            .expect("parse succeeds")
            .expect("command present")
    }

    #[test]
    fn parses_global_overrides_from_any_position() {
        let parsed = parse(&[
            "--sync-folder",
            "/tmp/flag",
            "list",
            "--cache-dir=/tmp/cache",
        ]);
        assert_eq!(
            parsed.sync_folder_flag.as_deref(),
            Some(Path::new("/tmp/flag"))
        );
        assert_eq!(parsed.cache_dir.as_deref(), Some(Path::new("/tmp/cache")));
        assert_eq!(parsed.command, Command::List { expand: None });

        let parsed = parse(&["-s", "/tmp/flag", "stats"]);
        assert_eq!(
            parsed.sync_folder_flag.as_deref(),
            Some(Path::new("/tmp/flag"))
        );
        assert_eq!(parsed.command, Command::Stats);
    }

    #[test]
    fn parses_positional_sync_folder_and_command_flags() {
        let parsed = parse(&[
            "search",
            "hello world",
            "/tmp/sync",
            "--scope",
            "snippets",
            "--limit",
            "5",
        ]);
        assert_eq!(
            parsed.command,
            Command::Search {
                query: "hello world".to_owned(),
                scope: SearchScope::SnippetsOnly,
                limit: 5
            }
        );
        assert_eq!(
            parsed.sync_folder_positional.as_deref(),
            Some(Path::new("/tmp/sync"))
        );

        let parsed = parse(&["list", "--expand=2"]);
        assert_eq!(parsed.command, Command::List { expand: Some(2) });

        let parsed = parse(&["reconcile", "--full", "/tmp/sync"]);
        assert_eq!(parsed.command, Command::Reconcile { full: true });

        let parsed = parse(&[
            "snippets",
            "add",
            "Title",
            "Body text",
            "--group",
            "work",
            "--order",
            "10",
        ]);
        assert_eq!(
            parsed.command,
            Command::SnippetsAdd {
                title: "Title".to_owned(),
                body: "Body text".to_owned(),
                group: Some("work".to_owned()),
                order: Some(10),
            }
        );

        let parsed = parse(&["snippets", "group-add", "Team Notes", "--order", "-3"]);
        assert_eq!(
            parsed.command,
            Command::SnippetsGroupAdd {
                name: "Team Notes".to_owned(),
                order: Some(-3)
            }
        );

        let parsed = parse(&["snippets", "list", "/tmp/sync"]);
        assert_eq!(parsed.command, Command::SnippetsList);
        assert_eq!(
            parsed.sync_folder_positional.as_deref(),
            Some(Path::new("/tmp/sync"))
        );

        let parsed = parse(&["snippets"]);
        assert_eq!(parsed.command, Command::SnippetsList);

        let parsed = parse(&["snippets", "show", "snippets/01_work/note.md"]);
        assert_eq!(
            parsed.command,
            Command::SnippetsShow {
                relative_path: PathBuf::from("snippets/01_work/note.md")
            }
        );

        let parsed = parse(&["add", "text", "clip body", "/tmp/sync"]);
        assert_eq!(
            parsed.command,
            Command::AddText {
                text: "clip body".to_owned()
            }
        );
        assert_eq!(
            parsed.sync_folder_positional.as_deref(),
            Some(Path::new("/tmp/sync"))
        );

        let parsed = parse(&["add", "image", "/tmp/pic.png"]);
        assert_eq!(
            parsed.command,
            Command::AddImage {
                image_path: PathBuf::from("/tmp/pic.png")
            }
        );

        let parsed = parse(&["add", "file", "/tmp/note.md"]);
        assert_eq!(
            parsed.command,
            Command::AddFile {
                file_path: PathBuf::from("/tmp/note.md")
            }
        );

        let parsed = parse(&["pin", "history/2026-12-15/010203000_ab12cd34.txt"]);
        assert_eq!(
            parsed.command,
            Command::Pin {
                relative_path: PathBuf::from("history/2026-12-15/010203000_ab12cd34.txt")
            }
        );

        let parsed = parse(&["unpin", "pinned/ab12cd34.txt", "/tmp/sync"]);
        assert_eq!(
            parsed.command,
            Command::Unpin {
                relative_path: PathBuf::from("pinned/ab12cd34.txt")
            }
        );

        let parsed = parse(&["init"]);
        assert_eq!(parsed.command, Command::Init);
        assert!(parsed.sync_folder_positional.is_none());

        let parsed = parse(&["config", "/tmp/sync"]);
        assert_eq!(parsed.command, Command::Config);
    }

    #[test]
    fn treats_double_dash_as_end_of_flags() {
        let parsed = parse(&["add", "text", "--", "--sync-folder"]);
        assert_eq!(
            parsed.command,
            Command::AddText {
                text: "--sync-folder".to_owned()
            }
        );
        assert!(parsed.sync_folder_flag.is_none());
        assert!(parsed.sync_folder_positional.is_none());
    }

    #[test]
    fn help_requests_yield_no_command() {
        let cases: &[&[&str]] = &[
            &["--help"],
            &["-h"],
            &["help"],
            &["list", "--help"],
            &["--help", "stats"],
        ];
        for values in cases {
            assert!(
                parse_args(&args(values)).expect("parse succeeds").is_none(),
                "{values:?}"
            );
        }
    }

    #[test]
    fn rejects_malformed_invocations() {
        assert_eq!(parse_args(&[]).expect_err("no args"), "missing command");
        assert!(parse_args(&args(&["nope"]))
            .expect_err("unknown command")
            .starts_with("unknown command: nope"));
        assert!(parse_args(&args(&["--sync-folder"]))
            .expect_err("missing value")
            .contains("--sync-folder requires a value"));
        assert!(parse_args(&args(&["pin"]))
            .expect_err("missing positional")
            .starts_with("usage: foldclip-cli pin"));
        assert!(parse_args(&args(&["init", "a", "b"]))
            .expect_err("too many positionals")
            .starts_with("usage: foldclip-cli init"));
        assert!(parse_args(&args(&["list", "--expand", "x"]))
            .expect_err("bad number")
            .contains("--expand expects a number"));
        assert!(parse_args(&args(&["search", "q", "--scope", "nope"]))
            .expect_err("bad scope")
            .starts_with("--scope expects"));
        assert!(parse_args(&args(&["stats", "--bogus"]))
            .expect_err("unknown flag")
            .contains("unknown option: --bogus"));
        assert!(parse_args(&args(&["add", "video", "x"]))
            .expect_err("unknown add kind")
            .starts_with("unknown add kind: video"));
        assert!(parse_args(&args(&["snippets", "rename", "x"]))
            .expect_err("unknown snippets subcommand")
            .starts_with("unknown snippets subcommand: rename"));
    }

    #[test]
    fn sync_folder_resolution_rejects_conflicts() {
        assert_eq!(
            resolve_sync_folder(Some(Path::new("/a/sync")), Some(Path::new("/a/sync")))
                .expect("same path twice"),
            PathBuf::from("/a/sync")
        );
        assert!(
            resolve_sync_folder(Some(Path::new("/a/sync")), Some(Path::new("/b/sync")))
                .expect_err("conflict")
                .starts_with("conflicting sync folder paths")
        );
        assert_eq!(
            resolve_sync_folder(None, Some(Path::new("/b/sync"))).expect("positional only"),
            PathBuf::from("/b/sync")
        );
    }

    #[test]
    fn cache_dir_resolution_prefers_overrides_then_hashes_sync_folder() {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let sync = temp.path().join("sync");
        fs::create_dir_all(&sync).expect("create sync dir");
        let canonical = fs::canonicalize(&sync).expect("canonicalize");

        assert_eq!(
            cache_dir_from(Some(Path::new("/tmp/custom")), None, &sync).expect("override"),
            PathBuf::from("/tmp/custom")
        );
        assert_eq!(
            cache_dir_from(None, Some(OsStr::new("/tmp/env-cache")), &sync).expect("env"),
            PathBuf::from("/tmp/env-cache")
        );
        assert_eq!(
            cache_dir_from(
                Some(Path::new("")),
                Some(OsStr::new("/tmp/env-cache")),
                &sync
            )
            .expect("empty override skips to env"),
            PathBuf::from("/tmp/env-cache")
        );

        let via_relative = cache_dir_from(None, None, &sync).expect("default via sync path");
        let via_canonical =
            cache_dir_from(None, None, &canonical).expect("default via canonical path");
        assert_eq!(via_relative, via_canonical);
        assert_eq!(
            via_relative.parent().and_then(Path::file_name),
            Some(OsStr::new("foldclip-cli"))
        );
        let digest = via_relative
            .file_name()
            .and_then(OsStr::to_str)
            .expect("digest component");
        assert_eq!(digest.len(), 16);
        assert!(digest.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert!(!via_relative.starts_with(&canonical));
    }
}
