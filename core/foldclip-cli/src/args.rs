//! Argument parsing and usage text for `foldclip-cli`.

use std::borrow::Cow;
use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

use foldclip_core::{OrderUpdate, SearchOptions, SearchScope};

pub(crate) const USAGE: &str = "\
foldclip-cli - Foldclip Sync Folder CLI and end-to-end verification harness

USAGE:
    foldclip-cli [OPTIONS] <COMMAND> [ARGS]

OPTIONS:
    -s, --sync-folder <PATH>  Sync Folder root (overrides FOLDCLIP_SYNC_FOLDER and the default
                              $HOME/.config/foldclip; when both the flag and the positional
                              path are given they must agree)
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
    snippets update <relative-path> [sync-folder] [--title <t>] [--body <b>] [--order <n>]
                                                  [--clear-order] [--enabled <true|false>]
                                                  Update a Snippet's title, body, order, or enabled
                                                  state
    snippets delete <relative-path> [sync-folder]
                                                  Delete a Snippet file
    snippets group-update <group> [sync-folder] [--name <n>] [--order <n>] [--clear-order]
                                                  [--enabled <true|false>]
                                                  Update a Snippet Group's name, order, or enabled
                                                  state
    snippets group-delete <group> [sync-folder]   Delete a Snippet Group and its Snippets
    reconcile [sync-folder] [--full]              Reconcile Local Cache incrementally (or from
                                                  scratch with --full) and print the report
    gc [sync-folder]                              Run History Clip garbage collection and
                                                  print the report
    stats [sync-folder]                           Print Clip/Snippet counts and total bytes
    help                                          Print this help message

PATH RESOLUTION:
    Sync Folder:  --sync-folder / positional [sync-folder] (must agree when both given) >
                  FOLDCLIP_SYNC_FOLDER > $HOME/.config/foldclip
    Local Cache:  --cache-dir > FOLDCLIP_CACHE_DIR > <user cache dir>/foldclip-cli/<sync-folder-hash>";

/// Fully parsed command line: the command, its positional `[sync-folder]`, and global overrides.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ParsedArgs {
    pub(crate) command: Command,
    pub(crate) sync_folder_positional: Option<PathBuf>,
    pub(crate) sync_folder_flag: Option<PathBuf>,
    pub(crate) cache_dir: Option<PathBuf>,
}

/// Commands supported by the CLI. The `Sync Folder` is carried outside the command.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Command {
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
    SnippetsUpdate {
        relative_path: PathBuf,
        title: Option<String>,
        body: Option<String>,
        order: OrderUpdate,
        enabled: Option<bool>,
    },
    SnippetsDelete {
        relative_path: PathBuf,
    },
    SnippetsGroupUpdate {
        group: String,
        name: Option<String>,
        order: OrderUpdate,
        enabled: Option<bool>,
    },
    SnippetsGroupDelete {
        group: String,
    },
    Reconcile {
        full: bool,
    },
    Gc,
    Stats,
}

/// Parses command-line arguments. Returns `Ok(None)` when help was requested.
pub(crate) fn parse_args(args: &[OsString]) -> Result<Option<ParsedArgs>, String> {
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
    if rest.is_empty() && !literals.is_empty() {
        // A leading `--` ends global flag parsing before the command; keep everything after it
        // literal while still treating the first literal token as the command name.
        rest.push(literals[0].clone());
        rest.push(OsString::from("--"));
        rest.extend_from_slice(&literals[1..]);
    } else if !literals.is_empty() {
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
        "gc" => (Command::Gc, sync_only(tokens, "gc")?),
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
pub(crate) struct FlagSpec<F> {
    long: &'static str,
    short: Option<&'static str>,
    takes_value: bool,
    kind: F,
}

pub(crate) const fn flag<F>(long: &'static str, takes_value: bool, kind: F) -> FlagSpec<F> {
    FlagSpec {
        long,
        short: None,
        takes_value,
        kind,
    }
}

#[derive(Clone, Copy)]
pub(crate) enum GlobalFlag {
    SyncFolder,
    CacheDir,
    Help,
}

pub(crate) const GLOBAL_FLAGS: &[FlagSpec<GlobalFlag>] = &[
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
pub(crate) enum CommandFlag {
    Expand,
    Scope,
    Limit,
    Order,
    Group,
    Full,
    Title,
    Body,
    Name,
    Enabled,
    ClearOrder,
}

pub(crate) const NO_FLAGS: &[FlagSpec<CommandFlag>] = &[];
pub(crate) const LIST_FLAGS: &[FlagSpec<CommandFlag>] =
    &[flag("--expand", true, CommandFlag::Expand)];
pub(crate) const SEARCH_FLAGS: &[FlagSpec<CommandFlag>] = &[
    flag("--scope", true, CommandFlag::Scope),
    flag("--limit", true, CommandFlag::Limit),
];
pub(crate) const ORDER_FLAGS: &[FlagSpec<CommandFlag>] =
    &[flag("--order", true, CommandFlag::Order)];
pub(crate) const SNIPPET_ADD_FLAGS: &[FlagSpec<CommandFlag>] = &[
    flag("--group", true, CommandFlag::Group),
    flag("--order", true, CommandFlag::Order),
];
pub(crate) const RECONCILE_FLAGS: &[FlagSpec<CommandFlag>] =
    &[flag("--full", false, CommandFlag::Full)];
pub(crate) const SNIPPET_UPDATE_FLAGS: &[FlagSpec<CommandFlag>] = &[
    flag("--title", true, CommandFlag::Title),
    flag("--body", true, CommandFlag::Body),
    flag("--order", true, CommandFlag::Order),
    flag("--clear-order", false, CommandFlag::ClearOrder),
    flag("--enabled", true, CommandFlag::Enabled),
];
pub(crate) const SNIPPET_GROUP_UPDATE_FLAGS: &[FlagSpec<CommandFlag>] = &[
    flag("--name", true, CommandFlag::Name),
    flag("--order", true, CommandFlag::Order),
    flag("--clear-order", false, CommandFlag::ClearOrder),
    flag("--enabled", true, CommandFlag::Enabled),
];

/// Splits `tokens` at the first bare `--` into the flag region and the literal arguments after it.
pub(crate) fn split_at_double_dash(tokens: &[OsString]) -> (&[OsString], &[OsString]) {
    match tokens.iter().position(|token| token == "--") {
        Some(boundary) => (&tokens[..boundary], &tokens[boundary + 1..]),
        None => (tokens, &[]),
    }
}

/// Prefixes `tokens` with a `--` marker when a leading `--` already put them in literal mode.
fn literal_region(tokens: &[OsString], literal_mode: bool) -> Cow<'_, [OsString]> {
    if !literal_mode {
        return Cow::Borrowed(tokens);
    }
    let mut marked = Vec::with_capacity(tokens.len() + 1);
    marked.push(OsString::from("--"));
    marked.extend_from_slice(tokens);
    Cow::Owned(marked)
}

/// Splits `tokens` into positional arguments, dispatching every recognized flag to `on_flag`
/// with its value (`None` for boolean flags). Unknown flags are rejected when `strict` and
/// otherwise passed through untouched for a later command-specific pass. A bare `--` ends flag
/// parsing: it is consumed and every later token becomes a positional argument.
pub(crate) fn split_tokens<F: Copy>(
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
pub(crate) fn split_flag(token: &OsStr) -> Option<(&str, Option<&OsStr>)> {
    let text = token.to_str()?;
    if !text.starts_with('-') || text.len() < 2 || is_negative_number(text) {
        return None;
    }
    match text.split_once('=') {
        Some((name, value)) => Some((name, Some(OsStr::new(value)))),
        None => Some((text, None)),
    }
}

fn is_negative_number(text: &str) -> bool {
    let Some(rest) = text.strip_prefix('-') else {
        return false;
    };
    let mut dots = 0usize;
    let mut digits = 0usize;
    for ch in rest.chars() {
        match ch {
            '0'..='9' => digits += 1,
            '.' if dots == 0 => dots += 1,
            _ => return false,
        }
    }
    digits > 0
}

/// Returns the inline value or consumes the next token as the value of `name`.
pub(crate) fn flag_value<'a>(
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

pub(crate) fn required_value<'a>(
    value: Option<&'a OsStr>,
    name: &str,
) -> Result<&'a OsStr, String> {
    value.ok_or_else(|| format!("{name} requires a value"))
}

pub(crate) fn utf8(value: &OsStr, what: &str) -> Result<String, String> {
    value
        .to_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("{what} must be valid UTF-8"))
}

/// Accumulates the mutually exclusive `--order` / `--clear-order` flags of the snippet
/// update commands into a single [`OrderUpdate`].
pub(crate) struct OrderAccumulator {
    order: OrderUpdate,
    order_given: bool,
    clear_given: bool,
}

impl OrderAccumulator {
    pub(crate) fn new() -> Self {
        Self {
            order: OrderUpdate::Keep,
            order_given: false,
            clear_given: false,
        }
    }

    pub(crate) fn set(&mut self, value: &OsStr) -> Result<(), String> {
        if self.clear_given {
            return Err("--order and --clear-order are mutually exclusive".to_owned());
        }
        self.order_given = true;
        self.order = OrderUpdate::Set(parse_number(value, "--order")?);
        Ok(())
    }

    pub(crate) fn clear(&mut self) -> Result<(), String> {
        if self.order_given {
            return Err("--order and --clear-order are mutually exclusive".to_owned());
        }
        self.clear_given = true;
        self.order = OrderUpdate::Clear;
        Ok(())
    }

    pub(crate) fn into_order(self) -> OrderUpdate {
        self.order
    }
}

impl Default for OrderAccumulator {
    fn default() -> Self {
        Self::new()
    }
}

pub(crate) fn parse_number<T: std::str::FromStr>(value: &OsStr, name: &str) -> Result<T, String> {
    value
        .to_str()
        .and_then(|text| text.parse().ok())
        .ok_or_else(|| format!("{name} expects a number, got {}", value.to_string_lossy()))
}

pub(crate) fn parse_bool_flag(value: &OsStr, name: &str) -> Result<bool, String> {
    match value.to_str() {
        Some("true") => Ok(true),
        Some("false") => Ok(false),
        _ => Err(format!(
            "{name} expects true or false, got {}",
            value.to_string_lossy()
        )),
    }
}

pub(crate) fn parse_scope(value: &OsStr) -> Result<SearchScope, String> {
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

pub(crate) fn ignore_flags(_: CommandFlag, _: Option<&OsStr>) -> Result<(), String> {
    Ok(())
}

/// Parses `tokens` (after the command name) into exactly `required` leading positional values
/// plus an optional trailing `[sync-folder]` path, dispatching `flags` to `on_flag`.
pub(crate) fn positionals(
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
pub(crate) fn sync_only(tokens: &[OsString], command: &str) -> Result<Option<PathBuf>, String> {
    positionals(
        tokens,
        NO_FLAGS,
        &format!("{command} [sync-folder]"),
        0,
        ignore_flags,
    )
    .map(|(_, sync_folder)| sync_folder)
}

fn split_leading_literal(tokens: &[OsString]) -> (bool, &[OsString]) {
    match tokens.first() {
        Some(token) if token == "--" => (true, &tokens[1..]),
        _ => (false, tokens),
    }
}

pub(crate) fn parse_add(tokens: &[OsString]) -> Result<(Command, Option<PathBuf>), String> {
    let (literal_mode, tokens) = split_leading_literal(tokens);
    let Some(kind) = tokens.first().and_then(|token| token.to_str()) else {
        return Err("usage: foldclip-cli add <text|file|image> <value> [sync-folder]".to_owned());
    };
    let rest_after_kind = tokens.get(1..).unwrap_or(&[]);
    let marked_rest = literal_region(rest_after_kind, literal_mode);
    let rest = marked_rest.as_ref();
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

pub(crate) fn parse_snippets(tokens: &[OsString]) -> Result<(Command, Option<PathBuf>), String> {
    let (literal_mode, tokens) = split_leading_literal(tokens);
    let sub = tokens.first().and_then(|token| token.to_str());
    let rest_after_sub = tokens.get(1..).unwrap_or(&[]);
    let marked_rest = literal_region(rest_after_sub, literal_mode);
    let rest = marked_rest.as_ref();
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
        Some("update") => {
            let mut title = None;
            let mut body = None;
            let mut enabled = None;
            let mut order_acc = OrderAccumulator::new();
            let (values, sync) = positionals(
                rest,
                SNIPPET_UPDATE_FLAGS,
                "snippets update <relative-path> [sync-folder] [--title <t>] [--body <b>] \
                 [--order <n>] [--clear-order] [--enabled <true|false>]",
                1,
                |kind, value| {
                    match kind {
                        CommandFlag::Title => {
                            title = Some(utf8(required_value(value, "--title")?, "--title")?)
                        }
                        CommandFlag::Body => {
                            body = Some(utf8(required_value(value, "--body")?, "--body")?)
                        }
                        CommandFlag::Enabled => {
                            enabled = Some(parse_bool_flag(
                                required_value(value, "--enabled")?,
                                "--enabled",
                            )?)
                        }
                        CommandFlag::Order => order_acc.set(required_value(value, "--order")?)?,
                        CommandFlag::ClearOrder => order_acc.clear()?,
                        _ => {}
                    }
                    Ok(())
                },
            )?;
            Ok((
                Command::SnippetsUpdate {
                    relative_path: PathBuf::from(&values[0]),
                    title,
                    body,
                    order: order_acc.into_order(),
                    enabled,
                },
                sync,
            ))
        }
        Some("delete") => {
            let (values, sync) = positionals(
                rest,
                NO_FLAGS,
                "snippets delete <relative-path> [sync-folder]",
                1,
                ignore_flags,
            )?;
            Ok((
                Command::SnippetsDelete {
                    relative_path: PathBuf::from(&values[0]),
                },
                sync,
            ))
        }
        Some("group-update") => {
            let mut name = None;
            let mut enabled = None;
            let mut order_acc = OrderAccumulator::new();
            let (values, sync) = positionals(
                rest,
                SNIPPET_GROUP_UPDATE_FLAGS,
                "snippets group-update <group> [sync-folder] [--name <n>] [--order <n>] \
                 [--clear-order] [--enabled <true|false>]",
                1,
                |kind, value| {
                    match kind {
                        CommandFlag::Name => {
                            name = Some(utf8(required_value(value, "--name")?, "--name")?)
                        }
                        CommandFlag::Enabled => {
                            enabled = Some(parse_bool_flag(
                                required_value(value, "--enabled")?,
                                "--enabled",
                            )?)
                        }
                        CommandFlag::Order => order_acc.set(required_value(value, "--order")?)?,
                        CommandFlag::ClearOrder => order_acc.clear()?,
                        _ => {}
                    }
                    Ok(())
                },
            )?;
            Ok((
                Command::SnippetsGroupUpdate {
                    group: utf8(&values[0], "snippets group-update <group>")?,
                    name,
                    order: order_acc.into_order(),
                    enabled,
                },
                sync,
            ))
        }
        Some("group-delete") => {
            let (values, sync) = positionals(
                rest,
                NO_FLAGS,
                "snippets group-delete <group> [sync-folder]",
                1,
                ignore_flags,
            )?;
            Ok((
                Command::SnippetsGroupDelete {
                    group: utf8(&values[0], "snippets group-delete <group>")?,
                },
                sync,
            ))
        }
        Some(folder) if rest_after_sub.is_empty() => {
            Ok((Command::SnippetsList, Some(PathBuf::from(folder))))
        }
        Some(other) => Err(format!(
            "unknown snippets subcommand: {other} (expected list, show, group-add, \
             group-update, group-delete, add, update, or delete)"
        )),
    }
}
