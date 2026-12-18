//! Command-line verification harness for `foldclip-core`.
//!
//! Every command targets a `Sync Folder` resolved in priority order from `--sync-folder` and the
//! positional `[sync-folder]` argument (which must agree when both are given),
//! `FOLDCLIP_SYNC_FOLDER`, and finally the platform default.
//! The `Local Cache` always lives outside the `Sync Folder` (see `paths::resolve_cache_dir`).
//! Argument parsing lives in [`args`] and path resolution in [`paths`].

mod args;
mod commands;
mod paths;

use std::env;
use std::ffi::OsString;
use std::process;

use args::{parse_args, USAGE};
use paths::resolve_sync_folder;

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

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::fs;
    use std::path::{Path, PathBuf};

    use foldclip_core::{SearchOptions, SearchScope};

    use super::*;
    use crate::args::*;
    use crate::paths::*;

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
    fn accepts_negative_positionals_leading_double_dash_and_default_snippets_list() {
        let parsed = parse(&["search", "-5", "--scope", "clips"]);
        assert_eq!(
            parsed.command,
            Command::Search {
                query: "-5".to_owned(),
                scope: SearchScope::ClipsOnly,
                limit: SearchOptions::default().limit,
            }
        );
        let parsed = parse(&["add", "text", "-42"]);
        assert_eq!(
            parsed.command,
            Command::AddText {
                text: "-42".to_owned()
            }
        );

        let parsed = parse(&["--", "list"]);
        assert_eq!(parsed.command, Command::List { expand: None });
        assert!(parsed.sync_folder_positional.is_none());

        let parsed = parse(&["--", "add", "text", "--sync-folder"]);
        assert_eq!(
            parsed.command,
            Command::AddText {
                text: "--sync-folder".to_owned()
            }
        );
        assert!(parsed.sync_folder_flag.is_none());

        let parsed = parse(&["snippets", "/tmp/sync"]);
        assert_eq!(parsed.command, Command::SnippetsList);
        assert_eq!(
            parsed.sync_folder_positional.as_deref(),
            Some(Path::new("/tmp/sync"))
        );
        let parsed = parse(&["--", "snippets", "/tmp/sync"]);
        assert_eq!(parsed.command, Command::SnippetsList);
        assert_eq!(
            parsed.sync_folder_positional.as_deref(),
            Some(Path::new("/tmp/sync"))
        );
        let parsed = parse(&["snippets", "--", "/tmp/sync"]);
        assert_eq!(parsed.command, Command::SnippetsList);
        assert_eq!(
            parsed.sync_folder_positional.as_deref(),
            Some(Path::new("/tmp/sync"))
        );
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
