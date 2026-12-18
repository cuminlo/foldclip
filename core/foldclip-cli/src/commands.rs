//! Command implementations for `foldclip-cli`.
//!
//! Commands that read clips and snippets reconcile the `Local Cache` first so their output
//! reflects the `Sync Folder` on disk, and commands that mutate clips or snippets reconcile
//! afterwards so the cache is consistent when the process exits. Purely file-backed commands
//! (`config`, snippet listing and showing) touch only the `Sync Folder`.
//! Output is line-oriented and escapes control characters so tests can match it deterministically.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use foldclip_core::{
    create_snippet, create_snippet_group, delete_snippet, delete_snippet_group,
    format_utc_date_and_time, list_snippet_groups, pin_clip, read_snippet, scan_snippets,
    unpin_clip, update_snippet, update_snippet_group, write_image_history_clip,
    write_text_history_clip, ClipKind, ClipSummary, ClipWriteOutcome, ClipZone, ConfigLoadResult,
    CreateSnippetGroupRequest, CreateSnippetRequest, DisplayConfig, GcReport, HistoryOverview,
    LocalCache, MovedClip, OrderUpdate, ReconcileReport, SearchOptions, SearchScope,
    SnippetSummary, SyncConfig, SyncFolder, UpdateSnippetGroupRequest, UpdateSnippetRequest,
    WriteClipOptions, INDEX_DB_FILE_NAME, UNCATEGORIZED_GROUP_ID,
};

use crate::args::Command;

/// Runs `command` against `sync_folder`, placing the `Local Cache` in `cache_dir` (or the
/// resolved default when `None`).
pub(crate) fn execute(
    command: Command,
    sync_folder: &Path,
    cache_dir: Option<&Path>,
) -> Result<(), String> {
    match command {
        Command::Init => init(sync_folder, cache_dir),
        Command::Config => config(sync_folder),
        Command::AddText { text } => add_text(sync_folder, cache_dir, &text),
        Command::AddFile { file_path } => add_file(sync_folder, cache_dir, &file_path),
        Command::AddImage { image_path } => add_image(sync_folder, cache_dir, &image_path),
        Command::Pin { relative_path } => pin(sync_folder, cache_dir, &relative_path),
        Command::Unpin { relative_path } => unpin(sync_folder, cache_dir, &relative_path),
        Command::List { expand } => list(sync_folder, cache_dir, expand),
        Command::Search {
            query,
            scope,
            limit,
        } => search(sync_folder, cache_dir, &query, scope, limit),
        Command::SnippetsList => snippets_list(sync_folder),
        Command::SnippetsShow { relative_path } => snippets_show(sync_folder, &relative_path),
        Command::SnippetsGroupAdd { name, order } => {
            snippets_group_add(sync_folder, cache_dir, &name, order)
        }
        Command::SnippetsAdd {
            title,
            body,
            group,
            order,
        } => snippets_add(
            sync_folder,
            cache_dir,
            &title,
            &body,
            group.as_deref(),
            order,
        ),
        Command::SnippetsUpdate {
            relative_path,
            title,
            body,
            order,
            enabled,
        } => snippets_update(
            sync_folder,
            cache_dir,
            &relative_path,
            title,
            body,
            order,
            enabled,
        ),
        Command::SnippetsDelete { relative_path } => {
            snippets_delete(sync_folder, cache_dir, &relative_path)
        }
        Command::SnippetsGroupUpdate {
            group,
            name,
            order,
            enabled,
        } => snippets_group_update(sync_folder, cache_dir, &group, name, order, enabled),
        Command::SnippetsGroupDelete { group } => {
            snippets_group_delete(sync_folder, cache_dir, &group)
        }
        Command::Reconcile { full } => reconcile(sync_folder, cache_dir, full),
        Command::Gc => gc(sync_folder, cache_dir),
        Command::Stats => stats(sync_folder, cache_dir),
    }
}

// --- Shared plumbing -------------------------------------------------------

/// Opens an existing `Sync Folder`.
fn open_folder(sync_folder: &Path) -> Result<SyncFolder, String> {
    SyncFolder::open(sync_folder).map_err(|err| err.to_string())
}

/// Loads the effective `SyncConfig`, forwarding non-fatal `config.toml` warnings to stderr.
fn load_config(folder: &SyncFolder) -> Result<ConfigLoadResult, String> {
    let loaded = SyncConfig::load_from_folder(folder.root()).map_err(|err| err.to_string())?;
    for warning in &loaded.warnings {
        eprintln!("warning [{}]: {}", warning.field, warning.message);
    }
    Ok(loaded)
}

/// Resolves the `Local Cache` directory and returns it together with an open cache.
fn open_cache(
    folder: &SyncFolder,
    cache_dir: Option<&Path>,
) -> Result<(PathBuf, LocalCache), String> {
    let dir = crate::paths::resolve_cache_dir(cache_dir, folder.root())?;
    let cache = LocalCache::open(folder, &dir).map_err(|err| err.to_string())?;
    Ok((dir, cache))
}

/// Runs an incremental `Reconcile` so queries see the current `Sync Folder`.
fn reconcile_cache(
    cache: &mut LocalCache,
    folder: &SyncFolder,
    config: &SyncConfig,
) -> Result<ReconcileReport, String> {
    cache
        .reconcile(folder, config)
        .map_err(|err| err.to_string())
}

/// Opens the `Sync Folder`, loads its config, reconciles the `Local Cache`, then runs `query`.
fn with_cache<T>(
    sync_folder: &Path,
    cache_dir: Option<&Path>,
    query: impl FnOnce(&SyncFolder, &SyncConfig, &mut LocalCache) -> Result<T, String>,
) -> Result<T, String> {
    let folder = open_folder(sync_folder)?;
    let config = load_config(&folder)?;
    let (_, mut cache) = open_cache(&folder, cache_dir)?;
    reconcile_cache(&mut cache, &folder, &config.config)?;
    query(&folder, &config.config, &mut cache)
}

/// Reads a file from disk, reporting the path on failure.
fn read_file(path: &Path) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|err| format!("cannot read {}: {err}", path.display()))
}

/// Reconciles after a mutation and prints the write outcome.
fn finish_write(
    folder: &SyncFolder,
    config: &SyncConfig,
    cache_dir: Option<&Path>,
    outcome: ClipWriteOutcome,
) -> Result<(), String> {
    let (_, mut cache) = open_cache(folder, cache_dir)?;
    reconcile_cache(&mut cache, folder, config)?;
    print_write_outcome(&outcome);
    Ok(())
}

/// Reconciles after a zone move and prints the move.
fn finish_move(
    folder: &SyncFolder,
    config: &SyncConfig,
    cache_dir: Option<&Path>,
    moved: &MovedClip,
) -> Result<(), String> {
    let (_, mut cache) = open_cache(folder, cache_dir)?;
    reconcile_cache(&mut cache, folder, config)?;
    let label = match moved.zone {
        ClipZone::Pinned => "Pinned Clip",
        ClipZone::History => "Unpinned Clip",
    };
    println!(
        "{label}: {} -> {}",
        moved.from_relative_path, moved.to_relative_path
    );
    Ok(())
}

fn kind_label(kind: ClipKind) -> &'static str {
    match kind {
        ClipKind::Text => "text",
        ClipKind::Image => "image",
        ClipKind::File => "file",
    }
}

fn scope_label(scope: SearchScope) -> &'static str {
    match scope {
        SearchScope::ClipsOnly => "clips",
        SearchScope::SnippetsOnly => "snippets",
        SearchScope::ClipsAndSnippets => "all",
    }
}

/// Formats `created_at_ms` as `YYYY-MM-DD HH:MM:SS.mmm` (UTC).
fn format_timestamp(created_at_ms: i64) -> String {
    match format_utc_date_and_time(created_at_ms) {
        Ok((date, time)) if time.len() == 9 => {
            let (hour, rest) = time.split_at(2);
            let (minute, rest) = rest.split_at(2);
            let (second, millis) = rest.split_at(2);
            format!("{date} {hour}:{minute}:{second}.{millis}")
        }
        _ => format!("<invalid timestamp {created_at_ms}>"),
    }
}

/// Replaces control characters so every `Clip` renders on exactly one line.
fn escape_preview(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\\' => escaped.push_str("\\\\"),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            '\u{2028}' => escaped.push_str("\\u{2028}"),
            '\u{2029}' => escaped.push_str("\\u{2029}"),
            ch if ch.is_control() => escaped.push_str(&format!("\\u{{{:04x}}}", ch as u32)),
            _ => escaped.push(ch),
        }
    }
    escaped
}

/// Renders one `ClipSummary` as a single line prefixed by its display `rank`.
fn clip_line(rank: &str, clip: &ClipSummary) -> String {
    let preview = if clip.preview_text.is_empty() && clip.kind == ClipKind::Image {
        match (clip.image_width, clip.image_height) {
            (Some(width), Some(height)) => format!("<image {width}x{height}>"),
            _ => "<image>".to_owned(),
        }
    } else {
        escape_preview(&clip.preview_text)
    };
    format!(
        "[{rank}] {}  {}  {} B  {}  | {}",
        format_timestamp(clip.created_at_ms),
        kind_label(clip.kind),
        clip.byte_size,
        clip.relative_path,
        preview
    )
}

/// Appends `[disabled]` / `[conflict]` markers to `line` when the snippet carries them.
fn push_snippet_markers(line: &mut String, snippet: &SnippetSummary) {
    if !snippet.enabled {
        line.push_str("  [disabled]");
    }
    if snippet.has_conflict {
        line.push_str("  [conflict]");
    }
}

/// Renders one snippet search hit as a single line prefixed by its result `rank`.
fn snippet_line(rank: usize, snippet: &SnippetSummary) -> String {
    let mut line = format!(
        "[{rank}] {}  ({})  {}",
        snippet.title, snippet.group_name, snippet.relative_path
    );
    push_snippet_markers(&mut line, snippet);
    line
}

fn print_write_outcome(outcome: &ClipWriteOutcome) {
    match outcome {
        ClipWriteOutcome::Written(clip) => {
            println!(
                "Wrote {} History Clip: {}",
                kind_label(clip.kind),
                clip.relative_path
            );
            println!("  hash: {}", clip.hash);
            println!("  bytes: {}", clip.byte_size);
            if let (Some(width), Some(height)) = (clip.image_width, clip.image_height) {
                println!("  dimensions: {width}x{height}");
            }
            if !clip.replaced_paths.is_empty() {
                println!(
                    "  deduplicated: removed {} duplicate(s)",
                    clip.replaced_paths.len()
                );
                for path in &clip.replaced_paths {
                    println!("    - {path}");
                }
            }
        }
        ClipWriteOutcome::SkippedPinned {
            existing_relative_path,
            hash,
        } => {
            println!(
                "Skipped write: identical Pinned Clip already exists: {existing_relative_path}"
            );
            println!("  hash: {hash}");
        }
    }
}

/// Deletes `index.db` and its WAL/SHM companions so the next `Reconcile` starts from scratch.
fn remove_cache_db(cache_dir: &Path) -> Result<(), String> {
    for suffix in ["", "-wal", "-shm"] {
        let mut path = cache_dir.join(INDEX_DB_FILE_NAME).into_os_string();
        path.push(suffix);
        let path = PathBuf::from(path);
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(err) => return Err(format!("cannot remove {}: {err}", path.display())),
        }
    }
    Ok(())
}

// --- Commands --------------------------------------------------------------

/// `init`: creates the `Sync Folder` skeleton and an empty `Local Cache`.
fn init(sync_folder: &Path, cache_dir: Option<&Path>) -> Result<(), String> {
    let folder = SyncFolder::init(sync_folder).map_err(|err| err.to_string())?;
    let (cache_dir, _) = open_cache(&folder, cache_dir)?;
    println!("Initialized Sync Folder: {}", folder.root().display());
    println!("Local Cache: {}", cache_dir.display());
    Ok(())
}

/// `config`: prints the effective `config.toml` values.
fn config(sync_folder: &Path) -> Result<(), String> {
    let folder = open_folder(sync_folder)?;
    let loaded = load_config(&folder)?;
    let config = &loaded.config;
    println!("Sync Folder: {}", folder.root().display());
    println!(
        "config.toml: {}",
        if loaded.existed {
            "present"
        } else {
            "missing (using defaults)"
        }
    );
    println!("history.max_items = {}", config.history.max_items);
    println!("history.max_age_days = {}", config.history.max_age_days);
    println!(
        "history.max_image_size_mb = {}",
        config.history.max_image_size_mb
    );
    println!(
        "history.max_text_size_mb = {}",
        config.history.max_text_size_mb
    );
    println!(
        "history.move_to_top_on_paste = {}",
        config.history.move_to_top_on_paste
    );
    println!(
        "display.default_visible_history = {}",
        config.display.default_visible_history
    );
    println!(
        "display.fold_group_size = {}",
        config.display.fold_group_size
    );
    Ok(())
}

/// `add text`: writes a plain-text `History Clip`.
fn add_text(sync_folder: &Path, cache_dir: Option<&Path>, text: &str) -> Result<(), String> {
    let folder = open_folder(sync_folder)?;
    let config = load_config(&folder)?;
    let outcome =
        write_text_history_clip(&folder, &config.config, text, &WriteClipOptions::default())
            .map_err(|err| err.to_string())?;
    finish_write(&folder, &config.config, cache_dir, outcome)
}

/// `add file`: writes a `History Clip` from a UTF-8 text file.
fn add_file(sync_folder: &Path, cache_dir: Option<&Path>, file_path: &Path) -> Result<(), String> {
    let text = String::from_utf8(read_file(file_path)?)
        .map_err(|_| format!("file is not valid UTF-8: {}", file_path.display()))?;
    add_text(sync_folder, cache_dir, &text)
}

/// `add image`: writes an image `History Clip` (PNG/JPEG/WebP/GIF).
fn add_image(
    sync_folder: &Path,
    cache_dir: Option<&Path>,
    image_path: &Path,
) -> Result<(), String> {
    let bytes = read_file(image_path)?;
    let folder = open_folder(sync_folder)?;
    let config = load_config(&folder)?;
    let outcome = write_image_history_clip(
        &folder,
        &config.config,
        &bytes,
        &WriteClipOptions::default(),
    )
    .map_err(|err| err.to_string())?;
    finish_write(&folder, &config.config, cache_dir, outcome)
}

/// `pin`: moves a `History Clip` into `pinned/`.
fn pin(sync_folder: &Path, cache_dir: Option<&Path>, relative_path: &Path) -> Result<(), String> {
    let folder = open_folder(sync_folder)?;
    let config = load_config(&folder)?;
    let moved = pin_clip(&folder, &config.config, relative_path).map_err(|err| err.to_string())?;
    finish_move(&folder, &config.config, cache_dir, &moved)
}

/// `unpin`: moves a `Pinned Clip` back into `history/`.
fn unpin(sync_folder: &Path, cache_dir: Option<&Path>, relative_path: &Path) -> Result<(), String> {
    let folder = open_folder(sync_folder)?;
    let config = load_config(&folder)?;
    let moved =
        unpin_clip(&folder, &config.config, relative_path).map_err(|err| err.to_string())?;
    finish_move(&folder, &config.config, cache_dir, &moved)
}

/// `list`: prints `Pinned Clips`, visible `History Clips`, and `Fold Groups`.
fn list(sync_folder: &Path, cache_dir: Option<&Path>, expand: Option<usize>) -> Result<(), String> {
    with_cache(sync_folder, cache_dir, |folder, config, cache| {
        let overview = cache
            .query_history_overview(&config.display)
            .map_err(|err| err.to_string())?;
        if let Some(index) = expand {
            let count = overview.fold_groups.len();
            if index >= count {
                return Err(format!(
                    "fold group index {index} does not exist ({count} fold group(s); valid range 0..{count})"
                ));
            }
        }
        println!("Sync Folder: {}", folder.root().display());
        print_overview(&overview);
        if let Some(index) = expand {
            print_expanded_group(cache, &config.display, &overview, index)?;
        }
        Ok(())
    })
}

fn print_overview(overview: &HistoryOverview) {
    println!("Pinned Clips ({}):", overview.pinned.len());
    if overview.pinned.is_empty() {
        println!("  (none)");
    }
    for (offset, clip) in overview.pinned.iter().enumerate() {
        println!("  {}", clip_line(&format!("p{}", offset + 1), clip));
    }

    println!(
        "Visible History Clips ({} of {}):",
        overview.visible_history.len(),
        overview.total_history_count
    );
    if overview.visible_history.is_empty() {
        println!("  (none)");
    }
    for (offset, clip) in overview.visible_history.iter().enumerate() {
        println!("  {}", clip_line(&(offset + 1).to_string(), clip));
    }

    println!("Fold Groups ({}):", overview.fold_groups.len());
    if overview.fold_groups.is_empty() {
        println!("  (none)");
    }
    for group in &overview.fold_groups {
        println!(
            "  [{}] ranks {}-{} ({} clips)",
            group.index, group.start_rank, group.end_rank, group.count
        );
    }
}

fn print_expanded_group(
    cache: &LocalCache,
    display: &DisplayConfig,
    overview: &HistoryOverview,
    index: usize,
) -> Result<(), String> {
    let group = &overview.fold_groups[index];
    let clips = cache
        .query_fold_group_clips(display, index)
        .map_err(|err| err.to_string())?;
    println!(
        "Expanded Fold Group {} (ranks {}-{}):",
        group.index, group.start_rank, group.end_rank
    );
    if clips.is_empty() {
        println!("  (none)");
    }
    for (offset, clip) in clips.iter().enumerate() {
        println!(
            "  {}",
            clip_line(&(group.start_rank + offset).to_string(), clip)
        );
    }
    Ok(())
}

/// `search`: full-text search over `Local Cache` for the requested scope.
fn search(
    sync_folder: &Path,
    cache_dir: Option<&Path>,
    query: &str,
    scope: SearchScope,
    limit: usize,
) -> Result<(), String> {
    with_cache(sync_folder, cache_dir, |_, _, cache| {
        let results = cache
            .search(query, SearchOptions { scope, limit })
            .map_err(|err| err.to_string())?;
        println!(
            "Search {query:?} (scope: {}, limit: {limit}):",
            scope_label(scope)
        );
        if scope != SearchScope::SnippetsOnly {
            println!("Clips ({}):", results.clips.len());
            if results.clips.is_empty() {
                println!("  (none)");
            }
            for (offset, clip) in results.clips.iter().enumerate() {
                println!("  {}", clip_line(&(offset + 1).to_string(), clip));
            }
        }
        if scope != SearchScope::ClipsOnly {
            println!("Snippets ({}):", results.snippets.len());
            if results.snippets.is_empty() {
                println!("  (none)");
            }
            for (offset, snippet) in results.snippets.iter().enumerate() {
                println!("  {}", snippet_line(offset + 1, snippet));
            }
        }
        Ok(())
    })
}

/// `snippets [list]`: prints every `Snippet Group` with its `Snippets`.
fn snippets_list(sync_folder: &Path) -> Result<(), String> {
    let folder = open_folder(sync_folder)?;
    let catalog = scan_snippets(&folder).map_err(|err| err.to_string())?;
    for warning in &catalog.warnings {
        eprintln!(
            "warning [{:?}] {}: {}",
            warning.kind, warning.relative_path, warning.message
        );
    }
    println!("Snippet Groups ({}):", catalog.groups.len());
    if catalog.groups.is_empty() {
        println!("  (none)");
    }
    for (index, group) in catalog.groups.iter().enumerate() {
        println!(
            "  [{index}] {}  ({})  order={}  enabled={}",
            group.name, group.id, group.order, group.enabled
        );
        for snippet in catalog
            .snippets
            .iter()
            .filter(|snippet| snippet.summary.group_id == group.id)
        {
            let summary = &snippet.summary;
            let mut line = format!(
                "    - {}  order={}  {}",
                summary.title, summary.order, summary.relative_path
            );
            push_snippet_markers(&mut line, summary);
            println!("{line}");
        }
    }
    Ok(())
}

/// `snippets show`: prints a `Snippet`'s metadata and body.
fn snippets_show(sync_folder: &Path, relative_path: &Path) -> Result<(), String> {
    let folder = open_folder(sync_folder)?;
    let relative_path = relative_path.to_string_lossy();
    let snippet = read_snippet(&folder, &relative_path).map_err(|err| err.to_string())?;
    let summary = &snippet.summary;
    println!("Title: {}", summary.title);
    println!("Group: {} ({})", summary.group_name, summary.group_id);
    println!("Order: {}", summary.order);
    println!("Enabled: {}", summary.enabled);
    println!("Path: {}", summary.relative_path);
    if summary.has_conflict {
        println!("Conflict: true");
    }
    println!("---");
    print!("{}", snippet.body);
    if !snippet.body.ends_with('\n') {
        println!();
    }
    Ok(())
}

/// `snippets group-add`: creates a `Snippet Group` under `snippets/`.
fn snippets_group_add(
    sync_folder: &Path,
    cache_dir: Option<&Path>,
    name: &str,
    order: Option<i32>,
) -> Result<(), String> {
    let folder = open_folder(sync_folder)?;
    let config = load_config(&folder)?;
    let mut request = CreateSnippetGroupRequest::new(name);
    request.order = order;
    let group = create_snippet_group(&folder, &request).map_err(|err| err.to_string())?;
    let (_, mut cache) = open_cache(&folder, cache_dir)?;
    reconcile_cache(&mut cache, &folder, &config.config)?;
    println!("Created Snippet Group: {}", group.name);
    println!("  id: {}", group.id);
    Ok(())
}

/// Resolves a `--group` selector (id, directory name, or display name) to a group id.
fn resolve_group_id(folder: &SyncFolder, selector: &str) -> Result<String, String> {
    let groups = list_snippet_groups(folder).map_err(|err| err.to_string())?;
    let matched = groups
        .iter()
        .find(|group| group.id == selector)
        .or_else(|| groups.iter().find(|group| group.dir_name == selector))
        .or_else(|| groups.iter().find(|group| group.name == selector));
    match matched {
        Some(group) => Ok(group.id.clone()),
        None => {
            let available: Vec<&str> = groups.iter().map(|group| group.id.as_str()).collect();
            Err(format!(
                "unknown snippet group: {selector} (available: {})",
                if available.is_empty() {
                    "(none)".to_owned()
                } else {
                    available.join(", ")
                }
            ))
        }
    }
}

/// `snippets add`: creates a `Snippet` (uncategorized unless `--group` is given).
fn snippets_add(
    sync_folder: &Path,
    cache_dir: Option<&Path>,
    title: &str,
    body: &str,
    group: Option<&str>,
    order: Option<i32>,
) -> Result<(), String> {
    let folder = open_folder(sync_folder)?;
    let config = load_config(&folder)?;
    let group_id = match group {
        Some(selector) => resolve_group_id(&folder, selector)?,
        None => UNCATEGORIZED_GROUP_ID.to_owned(),
    };
    let mut request = CreateSnippetRequest::new(group_id, title, body);
    request.order = order;
    let snippet = create_snippet(&folder, &request).map_err(|err| err.to_string())?;
    let (_, mut cache) = open_cache(&folder, cache_dir)?;
    reconcile_cache(&mut cache, &folder, &config.config)?;
    println!("Created Snippet: {}", snippet.summary.title);
    println!(
        "  group: {} ({})",
        snippet.summary.group_name, snippet.summary.group_id
    );
    println!("  path: {}", snippet.summary.relative_path);
    Ok(())
}

/// `snippets update`: updates a `Snippet`'s title, body, order, or enabled state.
fn snippets_update(
    sync_folder: &Path,
    cache_dir: Option<&Path>,
    relative_path: &Path,
    title: Option<String>,
    body: Option<String>,
    order: OrderUpdate,
    enabled: Option<bool>,
) -> Result<(), String> {
    let folder = open_folder(sync_folder)?;
    let config = load_config(&folder)?;
    let request = UpdateSnippetRequest {
        title,
        body,
        order,
        enabled,
    };
    let snippet = update_snippet(&folder, &relative_path.to_string_lossy(), &request)
        .map_err(|err| err.to_string())?;
    let (_, mut cache) = open_cache(&folder, cache_dir)?;
    reconcile_cache(&mut cache, &folder, &config.config)?;
    println!("Updated Snippet: {}", snippet.summary.title);
    println!(
        "  group: {} ({})",
        snippet.summary.group_name, snippet.summary.group_id
    );
    println!("  path: {}", snippet.summary.relative_path);
    Ok(())
}

/// `snippets delete`: removes a `Snippet` file.
fn snippets_delete(
    sync_folder: &Path,
    cache_dir: Option<&Path>,
    relative_path: &Path,
) -> Result<(), String> {
    let folder = open_folder(sync_folder)?;
    let config = load_config(&folder)?;
    let relative_path = relative_path.to_string_lossy();
    delete_snippet(&folder, &relative_path).map_err(|err| err.to_string())?;
    let (_, mut cache) = open_cache(&folder, cache_dir)?;
    reconcile_cache(&mut cache, &folder, &config.config)?;
    println!("Deleted Snippet: {relative_path}");
    Ok(())
}

/// `snippets group-update`: updates a `Snippet Group`'s name, order, or enabled state.
fn snippets_group_update(
    sync_folder: &Path,
    cache_dir: Option<&Path>,
    group: &str,
    name: Option<String>,
    order: OrderUpdate,
    enabled: Option<bool>,
) -> Result<(), String> {
    let folder = open_folder(sync_folder)?;
    let config = load_config(&folder)?;
    let group_id = resolve_group_id(&folder, group)?;
    let request = UpdateSnippetGroupRequest {
        name,
        order,
        enabled,
    };
    let updated =
        update_snippet_group(&folder, &group_id, &request).map_err(|err| err.to_string())?;
    let (_, mut cache) = open_cache(&folder, cache_dir)?;
    reconcile_cache(&mut cache, &folder, &config.config)?;
    println!("Updated Snippet Group: {}", updated.name);
    println!("  id: {}", updated.id);
    Ok(())
}

/// `snippets group-delete`: removes a `Snippet Group` directory and all its `Snippets`.
fn snippets_group_delete(
    sync_folder: &Path,
    cache_dir: Option<&Path>,
    group: &str,
) -> Result<(), String> {
    let folder = open_folder(sync_folder)?;
    let config = load_config(&folder)?;
    let group_id = resolve_group_id(&folder, group)?;
    delete_snippet_group(&folder, &group_id).map_err(|err| err.to_string())?;
    let (_, mut cache) = open_cache(&folder, cache_dir)?;
    reconcile_cache(&mut cache, &folder, &config.config)?;
    println!("Deleted Snippet Group: {group_id}");
    Ok(())
}

/// `reconcile`: rebuilds `Local Cache` incrementally (or from scratch with `--full`).
fn reconcile(sync_folder: &Path, cache_dir: Option<&Path>, full: bool) -> Result<(), String> {
    let folder = open_folder(sync_folder)?;
    let config = load_config(&folder)?;
    let dir = crate::paths::resolve_cache_dir(cache_dir, folder.root())?;
    if full {
        remove_cache_db(&dir)?;
    }
    let mut cache = LocalCache::open(&folder, &dir).map_err(|err| err.to_string())?;
    let report = reconcile_cache(&mut cache, &folder, &config.config)?;
    println!(
        "Reconcile ({}): {}",
        if full { "full" } else { "incremental" },
        folder.root().display()
    );
    println!(
        "  Clips: added={} updated={} removed={} unchanged={}",
        report.clips_added, report.clips_updated, report.clips_removed, report.clips_unchanged
    );
    println!(
        "  Snippets: added={} updated={} removed={} unchanged={}",
        report.snippets_added,
        report.snippets_updated,
        report.snippets_removed,
        report.snippets_unchanged
    );
    println!("  Warnings: {}", report.warnings.len());
    for warning in &report.warnings {
        eprintln!(
            "warning [{:?}] {}: {}",
            warning.kind, warning.relative_path, warning.message
        );
    }
    Ok(())
}

/// `gc`: reconciles then runs `History Clip` garbage collection and prints the report.
fn gc(sync_folder: &Path, cache_dir: Option<&Path>) -> Result<(), String> {
    let folder = open_folder(sync_folder)?;
    let config = load_config(&folder)?;
    let dir = crate::paths::resolve_cache_dir(cache_dir, folder.root())?;
    let mut cache = LocalCache::open(&folder, &dir).map_err(|err| err.to_string())?;
    reconcile_cache(&mut cache, &folder, &config.config)?;
    let report: GcReport = cache
        .run_gc(&folder, &config.config)
        .map_err(|err| err.to_string())?;
    println!("GC ({})", folder.root().display());
    println!("  Clips removed: {}", report.clips_removed);
    println!("  Sidecars removed: {}", report.sidecars_removed);
    println!(
        "  Conflict copies removed: {}",
        report.conflict_copies_removed
    );
    println!("  Thumbnails removed: {}", report.thumbnails_removed);
    println!(
        "  Empty date dirs removed: {}",
        report.empty_date_dirs_removed
    );
    Ok(())
}

/// `stats`: prints indexed counts and total bytes.
fn stats(sync_folder: &Path, cache_dir: Option<&Path>) -> Result<(), String> {
    with_cache(sync_folder, cache_dir, |folder, _, cache| {
        let stats = cache.stats().map_err(|err| err.to_string())?;
        println!("Sync Folder: {}", folder.root().display());
        println!("History Clips: {}", stats.history_count);
        println!("Pinned Clips: {}", stats.pinned_count);
        println!("Snippet Groups: {}", stats.snippet_group_count);
        println!("Snippets: {}", stats.snippet_count);
        println!("Total Bytes: {}", stats.total_bytes);
        Ok(())
    })
}
