//! `Snippet` and `Snippet Group` parsing, whitelisted YAML frontmatter, and CRUD operations.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use toml::Value;
use yaml_rust2::{Yaml, YamlLoader};

use crate::error::FoldclipError;
use crate::model::{Snippet, SnippetGroup, SnippetSummary};
use crate::sync_folder::{
    atomic_write, is_syncthing_conflict, should_ignore_path, SyncFolder, SNIPPETS_DIR_NAME,
};

/// Optional metadata filename inside a `Snippet Group` directory.
pub const FOLDER_META_FILE_NAME: &str = "_folder.toml";

/// Current `_folder.toml` schema version.
pub const CURRENT_FOLDER_META_SCHEMA: u32 = 1;

/// Virtual `SnippetGroup` ID for files placed directly under `snippets/`.
pub const UNCATEGORIZED_GROUP_ID: &str = "__uncategorized__";

/// Display name for the virtual uncategorized `SnippetGroup`.
pub const UNCATEGORIZED_GROUP_NAME: &str = "未分组 (Uncategorized)";

/// Fallback ascending sort weight when neither `_folder.toml` nor a numeric prefix specifies one.
pub const DEFAULT_SNIPPET_ORDER: i32 = i32::MAX;

const SUPPORTED_SNIPPET_EXTENSIONS: &[&str] = &["md", "txt"];
const SNIPPET_READ_LIMIT_BYTES: u64 = 10 * 1024 * 1024;
const DEFAULT_GROUP_FALLBACK_DIR: &str = "group";
const DEFAULT_SNIPPET_FALLBACK_STEM: &str = "snippet";

/// Optional `_folder.toml` metadata inside a `Snippet Group` directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderMetadata {
    /// Metadata schema version (currently `1`).
    pub schema: u32,
    /// Optional explicit display name overriding the directory name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Optional ascending sort order overriding the directory name prefix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<i32>,
    /// Optional flag controlling whether the group is active in the snippet panel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
}

impl Default for FolderMetadata {
    fn default() -> Self {
        Self {
            schema: CURRENT_FOLDER_META_SCHEMA,
            name: None,
            order: None,
            enabled: None,
        }
    }
}

/// Whitelisted YAML frontmatter fields recognized by Foldclip on `Snippet` files.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SnippetFrontmatter {
    /// Optional explicit snippet title overriding the filename stem.
    pub title: Option<String>,
    /// Optional ascending sort weight overriding the filename numeric prefix.
    pub order: Option<i32>,
    /// Optional active state flag (`None` defaults to `true`).
    pub enabled: Option<bool>,
}

/// Outcome of parsing a `Snippet` file's raw UTF-8 text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedSnippetContent {
    /// Extracted whitelisted frontmatter when all strict rules pass; otherwise `None`.
    pub frontmatter: Option<SnippetFrontmatter>,
    /// Exact static paste body with whitelisted frontmatter stripped (or raw text unchanged).
    pub body: String,
}

/// Inputs for rendering a `Snippet` file following the restraint rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnippetRenderInput<'a> {
    /// Target filename (e.g. `01_email.md`) used to check if title/order are already expressed.
    pub filename: &'a str,
    /// Effective display title of the snippet.
    pub title: &'a str,
    /// Effective ascending sort weight (`None` when unordered).
    pub order: Option<i32>,
    /// Whether the snippet is enabled.
    pub enabled: bool,
    /// Exact static paste body.
    pub body: &'a str,
}

/// Full snapshot of all `Snippet Group` and `Snippet` items scanned from `snippets/`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SnippetCatalog {
    /// Sorted list of discovered `SnippetGroup` entries.
    pub groups: Vec<SnippetGroup>,
    /// Sorted list of discovered `Snippet` entries across all groups.
    pub snippets: Vec<Snippet>,
}

/// Request payload for creating a new `Snippet Group` under `snippets/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateSnippetGroupRequest {
    /// Human-readable group display name.
    pub name: String,
    /// Optional ascending sort weight.
    pub order: Option<i32>,
    /// Whether the created group is enabled (`true` by default).
    pub enabled: bool,
}

impl CreateSnippetGroupRequest {
    /// Creates a request for an enabled `Snippet Group` with no explicit order.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            order: None,
            enabled: true,
        }
    }
}

/// Request payload for updating an existing `Snippet Group`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UpdateSnippetGroupRequest {
    /// Optional new display name.
    pub name: Option<String>,
    /// Optional order update (`Some(None)` clears the explicit order).
    pub order: Option<Option<i32>>,
    /// Optional enabled state update.
    pub enabled: Option<bool>,
}

/// Request payload for creating a new `Snippet` inside a `Snippet Group`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateSnippetRequest {
    /// Owning group ID (`snippets/...` relative dir, `""`, or [`UNCATEGORIZED_GROUP_ID`]).
    pub group_id: String,
    /// Snippet display title.
    pub title: String,
    /// Exact static paste body.
    pub body: String,
    /// Optional ascending sort weight.
    pub order: Option<i32>,
    /// Whether the snippet is enabled (`true` by default).
    pub enabled: bool,
}

impl CreateSnippetRequest {
    /// Creates a request for an enabled `Snippet` with no explicit order.
    pub fn new(
        group_id: impl Into<String>,
        title: impl Into<String>,
        body: impl Into<String>,
    ) -> Self {
        Self {
            group_id: group_id.into(),
            title: title.into(),
            body: body.into(),
            order: None,
            enabled: true,
        }
    }
}

/// Request payload for updating an existing `Snippet`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UpdateSnippetRequest {
    /// Optional new snippet title.
    pub title: Option<String>,
    /// Optional new static paste body.
    pub body: Option<String>,
    /// Optional order update (`Some(None)` clears explicit order).
    pub order: Option<Option<i32>>,
    /// Optional enabled state update.
    pub enabled: Option<bool>,
}

/// Returns `true` if `ext` (without leading dot) is a supported `Snippet` extension.
pub fn is_supported_snippet_extension(ext: &str) -> bool {
    SUPPORTED_SNIPPET_EXTENSIONS
        .iter()
        .any(|candidate| ext.eq_ignore_ascii_case(candidate))
}

/// Parses an optional `<digits>_<name>` sorting prefix from a filename stem or directory name.
pub fn parse_order_prefix(name: &str) -> (Option<i32>, &str) {
    let Some((prefix, rest)) = name.split_once('_') else {
        return (None, name);
    };
    if prefix.is_empty() || rest.is_empty() || !prefix.bytes().all(|b| b.is_ascii_digit()) {
        return (None, name);
    }
    match prefix.parse::<i32>() {
        Ok(order) => (Some(order), rest),
        Err(_) => (None, name),
    }
}

/// Parses a `Snippet` file's raw text under the strict whitelisted YAML frontmatter rule.
///
/// Frontmatter is stripped **only** when:
/// 1. Line 1 is exact `---` (followed by `\n` or `\r\n`),
/// 2. A subsequent standalone closing line is exact `---`,
/// 3. The enclosed block parses as a non-empty YAML mapping, and
/// 4. Every top-level key belongs to `{title, order, enabled, foldclip}` with valid types.
///
/// Otherwise, the entire input string is returned verbatim as the static paste `body`.
pub fn parse_snippet_content(raw: &str) -> ParsedSnippetContent {
    let fallback = || ParsedSnippetContent {
        frontmatter: None,
        body: raw.to_owned(),
    };

    let Some(after_open) = strip_exact_delimiter_line(raw) else {
        return fallback();
    };

    let Some((yaml_block, after_close)) = find_closing_delimiter(after_open) else {
        return fallback();
    };

    if yaml_block.trim().is_empty() {
        return fallback();
    }

    let Ok(docs) = YamlLoader::load_from_str(yaml_block) else {
        return fallback();
    };
    if docs.len() != 1 {
        return fallback();
    }

    let Yaml::Hash(ref map) = docs[0] else {
        return fallback();
    };
    if map.is_empty() {
        return fallback();
    }

    let mut fm = SnippetFrontmatter::default();
    for (key, value) in map {
        let Yaml::String(key_str) = key else {
            return fallback();
        };
        match key_str.as_str() {
            "title" => {
                let Yaml::String(title) = value else {
                    return fallback();
                };
                if !title.trim().is_empty() {
                    fm.title = Some(title.clone());
                }
            }
            "order" => {
                let Yaml::Integer(num) = value else {
                    return fallback();
                };
                let Ok(order) = i32::try_from(*num) else {
                    return fallback();
                };
                fm.order = Some(order);
            }
            "enabled" => {
                let Yaml::Boolean(enabled) = value else {
                    return fallback();
                };
                fm.enabled = Some(*enabled);
            }
            "foldclip" => {}
            _ => return fallback(),
        }
    }

    ParsedSnippetContent {
        frontmatter: Some(fm),
        body: after_close.to_owned(),
    }
}

/// Renders a `Snippet` file following the restraint rule.
///
/// When `enabled == true`, `title` matches the filename-derived title, and `order` matches the
/// filename numeric prefix, no YAML frontmatter is emitted and `input.body` is returned directly.
pub fn render_snippet_content(input: &SnippetRenderInput<'_>) -> String {
    let (filename_order, filename_title) = parse_snippet_filename(input.filename);

    let needs_title = input.title != filename_title;
    let needs_order = match input.order {
        Some(order) => filename_order != Some(order),
        None => filename_order.is_some(),
    };
    let needs_enabled = !input.enabled;

    if !needs_title && !needs_order && !needs_enabled {
        return input.body.to_owned();
    }

    let mut out = String::from("---\n");
    if needs_title {
        out.push_str("title: ");
        out.push_str(&format_yaml_string(input.title));
        out.push('\n');
    }
    if needs_order {
        if let Some(order) = input.order {
            out.push_str(&format!("order: {order}\n"));
        }
    }
    if needs_enabled {
        out.push_str("enabled: false\n");
    }
    out.push_str("---\n");
    out.push_str(input.body);
    out
}

/// Reads optional `_folder.toml` inside `dir`, falling back to defaults on malformed fields.
///
/// # Errors
///
/// Returns [`FoldclipError::Io`] if reading an existing `_folder.toml` fails.
pub fn read_folder_metadata(dir: &Path) -> Result<Option<FolderMetadata>, FoldclipError> {
    let path = dir.join(FOLDER_META_FILE_NAME);
    match fs::read_to_string(&path) {
        Ok(raw) => {
            let Ok(Value::Table(table)) = toml::from_str::<Value>(&raw) else {
                return Ok(Some(FolderMetadata::default()));
            };

            let schema = table
                .get("schema")
                .and_then(Value::as_integer)
                .and_then(|v| u32::try_from(v).ok())
                .filter(|v| *v > 0)
                .unwrap_or(CURRENT_FOLDER_META_SCHEMA);

            let name = table
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);

            let order = table
                .get("order")
                .and_then(Value::as_integer)
                .and_then(|v| i32::try_from(v).ok());

            let enabled = table.get("enabled").and_then(Value::as_bool);

            Ok(Some(FolderMetadata {
                schema,
                name,
                order,
                enabled,
            }))
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(FoldclipError::Io(err)),
    }
}

/// Atomically writes `_folder.toml` inside `dir`.
///
/// # Errors
///
/// Returns [`FoldclipError::FolderMetadataSerialize`] or [`FoldclipError::Io`] on failure.
pub fn write_folder_metadata(dir: &Path, metadata: &FolderMetadata) -> Result<(), FoldclipError> {
    let rendered =
        toml::to_string_pretty(metadata).map_err(FoldclipError::FolderMetadataSerialize)?;
    atomic_write(&dir.join(FOLDER_META_FILE_NAME), rendered.as_bytes())
}

/// Scans `snippets/` in `folder` and returns sorted `SnippetGroup` and `Snippet` entries.
///
/// # Errors
///
/// Returns [`FoldclipError::Io`] if directory traversal or reading a snippet file fails, or
/// [`FoldclipError::InvalidPath`] if a snippet file contains invalid UTF-8 or exceeds 10 MiB.
pub fn scan_snippets(folder: &SyncFolder) -> Result<SnippetCatalog, FoldclipError> {
    let snippets_root = folder.snippets_dir();
    if !snippets_root.exists() {
        return Ok(SnippetCatalog::default());
    }
    if !snippets_root.is_dir() {
        return Err(FoldclipError::InvalidPath(format!(
            "snippets path is not a directory: {}",
            snippets_root.display()
        )));
    }

    let mut groups = Vec::new();
    let mut snippets = Vec::new();

    scan_directory(
        &snippets_root,
        &snippets_root,
        true,
        &mut groups,
        &mut snippets,
    )?;

    groups.sort_by(|a, b| {
        (
            a.id == UNCATEGORIZED_GROUP_ID,
            a.order,
            a.name.to_lowercase(),
            &a.dir_name,
        )
            .cmp(&(
                b.id == UNCATEGORIZED_GROUP_ID,
                b.order,
                b.name.to_lowercase(),
                &b.dir_name,
            ))
    });

    snippets.sort_by(|a, b| {
        (
            a.summary.order,
            a.summary.title.to_lowercase(),
            &a.summary.relative_path,
        )
            .cmp(&(
                b.summary.order,
                b.summary.title.to_lowercase(),
                &b.summary.relative_path,
            ))
    });

    Ok(SnippetCatalog { groups, snippets })
}

/// Lists all discovered `Snippet Group` entries under `snippets/` in display order.
///
/// # Errors
///
/// Propagates any scan failure from [`scan_snippets`].
pub fn list_snippet_groups(folder: &SyncFolder) -> Result<Vec<SnippetGroup>, FoldclipError> {
    Ok(scan_snippets(folder)?.groups)
}

/// Lists all discovered `Snippet` entries under `snippets/` in display order.
///
/// # Errors
///
/// Propagates any scan failure from [`scan_snippets`].
pub fn list_snippets(folder: &SyncFolder) -> Result<Vec<Snippet>, FoldclipError> {
    Ok(scan_snippets(folder)?.snippets)
}

/// Reads a single `Snippet` identified by its `Sync Folder`-relative path (e.g. `snippets/work/a.md`).
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidPath`] if `relative_path` is malformed or outside `snippets/`,
/// or [`FoldclipError::NotFound`] if the file does not exist.
pub fn read_snippet(folder: &SyncFolder, relative_path: &str) -> Result<Snippet, FoldclipError> {
    let normalized_rel = normalize_snippet_relative_path(relative_path)?;
    let full_path = folder.root().join(&normalized_rel);
    if !full_path.is_file() {
        return Err(FoldclipError::NotFound(format!(
            "snippet not found: {normalized_rel}"
        )));
    }

    let (group_id, group_name, group_enabled) =
        resolve_owning_group_for_file(folder, &normalized_rel)?;
    load_snippet_file(
        &full_path,
        &normalized_rel,
        &group_id,
        &group_name,
        group_enabled,
    )
}

/// Creates a new `Snippet Group` directory under `snippets/`.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidPath`] if `request.name` is blank or produces an unsafe path,
/// or [`FoldclipError::AlreadyExists`] if the target directory already exists.
pub fn create_snippet_group(
    folder: &SyncFolder,
    request: &CreateSnippetGroupRequest,
) -> Result<SnippetGroup, FoldclipError> {
    let trimmed_name = request.name.trim();
    if trimmed_name.is_empty() {
        return Err(FoldclipError::InvalidPath(
            "snippet group name cannot be empty".to_owned(),
        ));
    }

    let safe_stem = sanitize_fs_segment(trimmed_name, DEFAULT_GROUP_FALLBACK_DIR);
    let dir_segment = match request.order {
        Some(order) if order >= 0 => format!("{order:02}_{safe_stem}"),
        _ => safe_stem,
    };

    let snippets_root = folder.snippets_dir();
    fs::create_dir_all(&snippets_root)?;

    let dir_path = snippets_root.join(&dir_segment);
    if dir_path.exists() {
        return Err(FoldclipError::AlreadyExists(format!(
            "snippet group directory already exists: {dir_segment}"
        )));
    }
    fs::create_dir_all(&dir_path)?;

    let (default_order, default_name) = default_group_order_and_name(&dir_segment);
    let needs_name = trimmed_name != default_name;
    let needs_order = match request.order {
        Some(order) => default_order != Some(order),
        None => default_order.is_some(),
    };
    let needs_enabled = !request.enabled;

    if needs_name || needs_order || needs_enabled {
        let meta = FolderMetadata {
            schema: CURRENT_FOLDER_META_SCHEMA,
            name: needs_name.then(|| trimmed_name.to_owned()),
            order: needs_order.then_some(request.order).flatten(),
            enabled: needs_enabled.then_some(false),
        };
        write_folder_metadata(&dir_path, &meta)?;
    }

    let id = format!("{SNIPPETS_DIR_NAME}/{dir_segment}");
    Ok(SnippetGroup {
        id,
        name: trimmed_name.to_owned(),
        dir_name: dir_segment,
        order: request.order.unwrap_or(DEFAULT_SNIPPET_ORDER),
        enabled: request.enabled,
        snippet_count: 0,
    })
}

/// Updates metadata (`_folder.toml`) for an existing `Snippet Group`.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidPath`] for the virtual uncategorized group, invalid group IDs,
/// or blank names; returns [`FoldclipError::NotFound`] if the group directory does not exist.
pub fn update_snippet_group(
    folder: &SyncFolder,
    group_id: &str,
    request: &UpdateSnippetGroupRequest,
) -> Result<SnippetGroup, FoldclipError> {
    let dir_rel_under_snippets = normalize_group_dir_under_snippets(group_id)?;
    let dir_path = folder.snippets_dir().join(&dir_rel_under_snippets);
    if !dir_path.is_dir() {
        return Err(FoldclipError::NotFound(format!(
            "snippet group not found: {group_id}"
        )));
    }

    let existing_meta = read_folder_metadata(&dir_path)?.unwrap_or_default();
    let (default_order, default_name) = default_group_order_and_name(&dir_rel_under_snippets);

    let next_name = match &request.name {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err(FoldclipError::InvalidPath(
                    "snippet group name cannot be empty".to_owned(),
                ));
            }
            trimmed.to_owned()
        }
        None => existing_meta
            .name
            .clone()
            .unwrap_or_else(|| default_name.clone()),
    };

    let next_order = match request.order {
        Some(order_opt) => order_opt,
        None => existing_meta.order.or(default_order),
    };

    let next_enabled = request
        .enabled
        .unwrap_or_else(|| existing_meta.enabled.unwrap_or(true));

    let needs_name = next_name != default_name;
    let needs_order = match next_order {
        Some(order) => default_order != Some(order),
        None => default_order.is_some(),
    };
    let needs_enabled = !next_enabled;

    let meta_path = dir_path.join(FOLDER_META_FILE_NAME);
    if !needs_name && !needs_order && !needs_enabled {
        if meta_path.exists() {
            fs::remove_file(&meta_path)?;
        }
    } else {
        let meta = FolderMetadata {
            schema: CURRENT_FOLDER_META_SCHEMA,
            name: needs_name.then_some(next_name),
            order: needs_order.then_some(next_order).flatten(),
            enabled: needs_enabled.then_some(false),
        };
        write_folder_metadata(&dir_path, &meta)?;
    }

    let canonical_id = format!("{SNIPPETS_DIR_NAME}/{dir_rel_under_snippets}");
    scan_snippets(folder)?
        .groups
        .into_iter()
        .find(|group| group.id == canonical_id)
        .ok_or_else(|| FoldclipError::NotFound(format!("snippet group not found: {group_id}")))
}

/// Deletes an existing `Snippet Group` directory and all its files from `snippets/`.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidPath`] for the virtual uncategorized group or invalid IDs,
/// and [`FoldclipError::NotFound`] if the directory does not exist.
pub fn delete_snippet_group(folder: &SyncFolder, group_id: &str) -> Result<(), FoldclipError> {
    let dir_rel_under_snippets = normalize_group_dir_under_snippets(group_id)?;
    let dir_path = folder.snippets_dir().join(&dir_rel_under_snippets);
    if !dir_path.is_dir() {
        return Err(FoldclipError::NotFound(format!(
            "snippet group not found: {group_id}"
        )));
    }
    fs::remove_dir_all(&dir_path)?;
    Ok(())
}

/// Creates a new `.md` `Snippet` file inside the specified `Snippet Group`.
///
/// Follows the restraint rule: when `enabled == true` and title/order match the generated filename,
/// no YAML frontmatter is written.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidPath`] if `request.title` is blank or `group_id` is invalid,
/// or [`FoldclipError::NotFound`] if the target group directory does not exist.
pub fn create_snippet(
    folder: &SyncFolder,
    request: &CreateSnippetRequest,
) -> Result<Snippet, FoldclipError> {
    let trimmed_title = request.title.trim();
    if trimmed_title.is_empty() {
        return Err(FoldclipError::InvalidPath(
            "snippet title cannot be empty".to_owned(),
        ));
    }

    let (target_dir, dir_rel_prefix) =
        if request.group_id.is_empty() || request.group_id == UNCATEGORIZED_GROUP_ID {
            let root = folder.snippets_dir();
            fs::create_dir_all(&root)?;
            (root, SNIPPETS_DIR_NAME.to_owned())
        } else {
            let dir_rel = normalize_group_dir_under_snippets(&request.group_id)?;
            let dir_path = folder.snippets_dir().join(&dir_rel);
            if !dir_path.is_dir() {
                return Err(FoldclipError::NotFound(format!(
                    "snippet group not found: {}",
                    request.group_id
                )));
            }
            (dir_path, format!("{SNIPPETS_DIR_NAME}/{dir_rel}"))
        };

    let filename = allocate_unique_snippet_filename(&target_dir, trimmed_title, request.order);
    let rendered = render_snippet_content(&SnippetRenderInput {
        filename: &filename,
        title: trimmed_title,
        order: request.order,
        enabled: request.enabled,
        body: &request.body,
    });

    atomic_write(&target_dir.join(&filename), rendered.as_bytes())?;
    let relative_path = format!("{dir_rel_prefix}/{filename}");
    read_snippet(folder, &relative_path)
}

/// Updates an existing `Snippet` file in place using atomic write and the restraint rule.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidPath`] for invalid paths or blank titles, and
/// [`FoldclipError::NotFound`] if the target snippet does not exist.
pub fn update_snippet(
    folder: &SyncFolder,
    relative_path: &str,
    request: &UpdateSnippetRequest,
) -> Result<Snippet, FoldclipError> {
    let normalized_rel = normalize_snippet_relative_path(relative_path)?;
    let full_path = folder.root().join(&normalized_rel);
    if !full_path.is_file() {
        return Err(FoldclipError::NotFound(format!(
            "snippet not found: {normalized_rel}"
        )));
    }

    let existing = read_snippet(folder, &normalized_rel)?;
    let raw = read_utf8_snippet_file(&full_path)?;
    let parsed = parse_snippet_content(&raw);
    let filename = Path::new(&normalized_rel)
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| FoldclipError::InvalidPath(format!("invalid filename: {normalized_rel}")))?;
    let (filename_order, _) = parse_snippet_filename(filename);

    let next_title = match &request.title {
        Some(title) => {
            let trimmed = title.trim();
            if trimmed.is_empty() {
                return Err(FoldclipError::InvalidPath(
                    "snippet title cannot be empty".to_owned(),
                ));
            }
            trimmed.to_owned()
        }
        None => existing.summary.title,
    };

    let existing_explicit_order = parsed
        .frontmatter
        .as_ref()
        .and_then(|fm| fm.order)
        .or(filename_order);
    let next_order = match request.order {
        Some(order_opt) => order_opt,
        None => existing_explicit_order,
    };

    let existing_own_enabled = parsed
        .frontmatter
        .as_ref()
        .and_then(|fm| fm.enabled)
        .unwrap_or(true);
    let next_enabled = request.enabled.unwrap_or(existing_own_enabled);

    let next_body = request.body.as_deref().unwrap_or(&existing.body);

    let rendered = render_snippet_content(&SnippetRenderInput {
        filename,
        title: &next_title,
        order: next_order,
        enabled: next_enabled,
        body: next_body,
    });

    atomic_write(&full_path, rendered.as_bytes())?;
    read_snippet(folder, &normalized_rel)
}

/// Deletes an existing `Snippet` file from disk.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidPath`] if `relative_path` is malformed, or
/// [`FoldclipError::NotFound`] if the file does not exist.
pub fn delete_snippet(folder: &SyncFolder, relative_path: &str) -> Result<(), FoldclipError> {
    let normalized_rel = normalize_snippet_relative_path(relative_path)?;
    let full_path = folder.root().join(&normalized_rel);
    if !full_path.is_file() {
        return Err(FoldclipError::NotFound(format!(
            "snippet not found: {normalized_rel}"
        )));
    }
    fs::remove_file(&full_path)?;
    Ok(())
}

fn scan_directory(
    snippets_root: &Path,
    current_dir: &Path,
    parent_enabled: bool,
    groups: &mut Vec<SnippetGroup>,
    snippets: &mut Vec<Snippet>,
) -> Result<(), FoldclipError> {
    let dir_rel_under_snippets = current_dir
        .strip_prefix(snippets_root)
        .map_err(|_| FoldclipError::InvalidPath("directory escaped snippets root".to_owned()))?;
    let is_root = dir_rel_under_snippets.as_os_str().is_empty();

    let folder_meta = if is_root {
        None
    } else {
        read_folder_metadata(current_dir)?
    };

    let effective_enabled = if is_root {
        true
    } else {
        parent_enabled
            && folder_meta
                .as_ref()
                .and_then(|meta| meta.enabled)
                .unwrap_or(true)
    };

    let (group_id, group_name, dir_name, group_order) = if is_root {
        (
            UNCATEGORIZED_GROUP_ID.to_owned(),
            UNCATEGORIZED_GROUP_NAME.to_owned(),
            String::new(),
            DEFAULT_SNIPPET_ORDER,
        )
    } else {
        let dir_rel_posix = path_to_posix(dir_rel_under_snippets);
        let (default_order, default_name) = default_group_order_and_name(&dir_rel_posix);
        let name = folder_meta
            .as_ref()
            .and_then(|meta| meta.name.clone())
            .unwrap_or(default_name);
        let order = folder_meta
            .as_ref()
            .and_then(|meta| meta.order)
            .or(default_order)
            .unwrap_or(DEFAULT_SNIPPET_ORDER);
        (
            format!("{SNIPPETS_DIR_NAME}/{dir_rel_posix}"),
            name,
            dir_rel_posix,
            order,
        )
    };

    let mut entries: Vec<(String, PathBuf, fs::FileType)> = Vec::new();
    for entry_res in fs::read_dir(current_dir)? {
        let entry = entry_res?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let entry_path = entry.path();
        let rel_to_sync = if is_root {
            PathBuf::from(SNIPPETS_DIR_NAME).join(&name)
        } else {
            PathBuf::from(SNIPPETS_DIR_NAME)
                .join(dir_rel_under_snippets)
                .join(&name)
        };
        if should_ignore_path(&rel_to_sync) {
            continue;
        }
        let file_type = entry.file_type()?;
        entries.push((name, entry_path, file_type));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));

    let mut child_dirs = Vec::new();
    let mut local_snippets = Vec::new();

    for (name, entry_path, file_type) in entries {
        if file_type.is_dir() {
            child_dirs.push(entry_path);
            continue;
        }
        if !file_type.is_file() || name == FOLDER_META_FILE_NAME {
            continue;
        }
        let Some(ext) = entry_path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        if !is_supported_snippet_extension(ext) {
            continue;
        }

        let rel_to_sync_posix = if is_root {
            format!("{SNIPPETS_DIR_NAME}/{name}")
        } else {
            format!("{SNIPPETS_DIR_NAME}/{dir_name}/{name}")
        };

        let snippet = load_snippet_file(
            &entry_path,
            &rel_to_sync_posix,
            &group_id,
            &group_name,
            effective_enabled,
        )?;
        local_snippets.push(snippet);
    }

    let snippet_count = local_snippets.len();
    snippets.extend(local_snippets);

    let is_top_level_subdir = !is_root && dir_rel_under_snippets.components().count() == 1;
    let should_emit_group = if is_root {
        snippet_count > 0
    } else {
        snippet_count > 0 || folder_meta.is_some() || (is_top_level_subdir && child_dirs.is_empty())
    };

    if should_emit_group {
        groups.push(SnippetGroup {
            id: group_id,
            name: group_name,
            dir_name,
            order: group_order,
            enabled: effective_enabled,
            snippet_count,
        });
    }

    for child_dir in child_dirs {
        scan_directory(
            snippets_root,
            &child_dir,
            effective_enabled,
            groups,
            snippets,
        )?;
    }

    Ok(())
}

fn load_snippet_file(
    full_path: &Path,
    relative_path_posix: &str,
    group_id: &str,
    group_name: &str,
    group_enabled: bool,
) -> Result<Snippet, FoldclipError> {
    let raw = read_utf8_snippet_file(full_path)?;
    let parsed = parse_snippet_content(&raw);

    let filename = full_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| {
            FoldclipError::InvalidPath(format!("invalid snippet filename: {relative_path_posix}"))
        })?;
    let (filename_order, filename_title) = parse_snippet_filename(filename);

    let title = parsed
        .frontmatter
        .as_ref()
        .and_then(|fm| fm.title.clone())
        .unwrap_or(filename_title);
    let order = parsed
        .frontmatter
        .as_ref()
        .and_then(|fm| fm.order)
        .or(filename_order)
        .unwrap_or(DEFAULT_SNIPPET_ORDER);
    let own_enabled = parsed
        .frontmatter
        .as_ref()
        .and_then(|fm| fm.enabled)
        .unwrap_or(true);

    let has_conflict = is_syncthing_conflict(Path::new(relative_path_posix));

    Ok(Snippet {
        summary: SnippetSummary {
            id: relative_path_posix.to_owned(),
            group_id: group_id.to_owned(),
            group_name: group_name.to_owned(),
            title,
            order,
            enabled: group_enabled && own_enabled,
            relative_path: relative_path_posix.to_owned(),
            has_conflict,
        },
        body: parsed.body,
    })
}

fn resolve_owning_group_for_file(
    folder: &SyncFolder,
    normalized_rel: &str,
) -> Result<(String, String, bool), FoldclipError> {
    let under_snippets = normalized_rel
        .strip_prefix(&format!("{SNIPPETS_DIR_NAME}/"))
        .ok_or_else(|| {
            FoldclipError::InvalidPath(format!("outside snippets/: {normalized_rel}"))
        })?;

    let Some((dir_rel_posix, _)) = under_snippets.rsplit_once('/') else {
        return Ok((
            UNCATEGORIZED_GROUP_ID.to_owned(),
            UNCATEGORIZED_GROUP_NAME.to_owned(),
            true,
        ));
    };

    let mut current = folder.snippets_dir();
    let mut enabled = true;
    let mut leaf_meta = None;
    for segment in dir_rel_posix.split('/') {
        current = current.join(segment);
        let meta = read_folder_metadata(&current)?;
        if let Some(ref m) = meta {
            enabled = enabled && m.enabled.unwrap_or(true);
        }
        leaf_meta = meta;
    }

    let (_, default_name) = default_group_order_and_name(dir_rel_posix);
    let group_name = leaf_meta.and_then(|m| m.name).unwrap_or(default_name);
    let group_id = format!("{SNIPPETS_DIR_NAME}/{dir_rel_posix}");
    Ok((group_id, group_name, enabled))
}

fn read_utf8_snippet_file(path: &Path) -> Result<String, FoldclipError> {
    let file = File::open(path)?;
    let byte_size = file.metadata()?.len();
    if byte_size > SNIPPET_READ_LIMIT_BYTES {
        return Err(FoldclipError::InvalidPath(format!(
            "snippet file exceeds 10 MiB limit: {}",
            path.display()
        )));
    }
    let mut content = String::new();
    file.take(SNIPPET_READ_LIMIT_BYTES + 1)
        .read_to_string(&mut content)
        .map_err(|err| {
            if err.kind() == io::ErrorKind::InvalidData {
                FoldclipError::InvalidPath(format!(
                    "snippet file is not valid UTF-8: {}",
                    path.display()
                ))
            } else {
                FoldclipError::Io(err)
            }
        })?;
    Ok(content)
}

fn strip_exact_delimiter_line(input: &str) -> Option<&str> {
    if let Some(rest) = input.strip_prefix("---\r\n") {
        Some(rest)
    } else {
        input.strip_prefix("---\n")
    }
}

fn find_closing_delimiter(after_open: &str) -> Option<(&str, &str)> {
    let mut offset = 0;
    for line in after_open.split_inclusive('\n') {
        let line_without_nl = line.strip_suffix('\n').unwrap_or(line);
        let line_trimmed_eol = line_without_nl
            .strip_suffix('\r')
            .unwrap_or(line_without_nl);
        if line_trimmed_eol == "---" {
            let yaml_block = &after_open[..offset];
            let after_close = &after_open[offset + line.len()..];
            return Some((yaml_block, after_close));
        }
        offset += line.len();
    }
    None
}

fn parse_snippet_filename(filename: &str) -> (Option<i32>, String) {
    let stem = match filename.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem,
        _ => filename,
    };
    let (order, title) = parse_order_prefix(stem);
    (order, title.to_owned())
}

fn default_group_order_and_name(dir_rel_posix: &str) -> (Option<i32>, String) {
    let mut parts = Vec::new();
    let mut leaf_order = None;
    for segment in dir_rel_posix.split('/') {
        let (order, clean) = parse_order_prefix(segment);
        leaf_order = order;
        parts.push(clean);
    }
    (leaf_order, parts.join("/"))
}

fn normalize_snippet_relative_path(relative_path: &str) -> Result<String, FoldclipError> {
    let segments = validate_relative_segments(relative_path)?;
    if segments.len() < 2 || segments[0] != SNIPPETS_DIR_NAME {
        return Err(FoldclipError::InvalidPath(format!(
            "snippet path must reside inside {SNIPPETS_DIR_NAME}/: {relative_path}"
        )));
    }
    let filename = segments.last().copied().unwrap_or_default();
    if filename == FOLDER_META_FILE_NAME {
        return Err(FoldclipError::InvalidPath(format!(
            "cannot treat {FOLDER_META_FILE_NAME} as a snippet: {relative_path}"
        )));
    }
    let ext = Path::new(filename)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default();
    if !is_supported_snippet_extension(ext) {
        return Err(FoldclipError::InvalidPath(format!(
            "unsupported snippet extension for {relative_path}"
        )));
    }
    let normalized = segments.join("/");
    if should_ignore_path(Path::new(&normalized)) {
        return Err(FoldclipError::InvalidPath(format!(
            "ignored path is not accessible as a snippet: {normalized}"
        )));
    }
    Ok(normalized)
}

fn normalize_group_dir_under_snippets(group_id: &str) -> Result<String, FoldclipError> {
    if group_id == UNCATEGORIZED_GROUP_ID {
        return Err(FoldclipError::InvalidPath(
            "cannot mutate the virtual uncategorized group".to_owned(),
        ));
    }
    let segments = validate_relative_segments(group_id)?;
    let under_snippets = if segments.first().copied() == Some(SNIPPETS_DIR_NAME) {
        &segments[1..]
    } else {
        &segments[..]
    };
    if under_snippets.is_empty() {
        return Err(FoldclipError::InvalidPath(format!(
            "group ID cannot point to snippets root: {group_id}"
        )));
    }
    let rel_to_sync = format!("{SNIPPETS_DIR_NAME}/{}", under_snippets.join("/"));
    if should_ignore_path(Path::new(&rel_to_sync)) {
        return Err(FoldclipError::InvalidPath(format!(
            "ignored directory cannot be used as a snippet group: {rel_to_sync}"
        )));
    }
    Ok(under_snippets.join("/"))
}

fn validate_relative_segments(raw_path: &str) -> Result<Vec<&str>, FoldclipError> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() || trimmed.contains('\\') || trimmed.starts_with('/') {
        return Err(FoldclipError::InvalidPath(format!(
            "invalid relative path: {raw_path}"
        )));
    }
    let mut segments = Vec::new();
    for segment in trimmed.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(FoldclipError::InvalidPath(format!(
                "invalid path segment in: {raw_path}"
            )));
        }
        for comp in Path::new(segment).components() {
            if !matches!(comp, Component::Normal(_)) {
                return Err(FoldclipError::InvalidPath(format!(
                    "unsafe path component in: {raw_path}"
                )));
            }
        }
        segments.push(segment);
    }
    Ok(segments)
}

fn sanitize_fs_segment(raw: &str, fallback: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.trim().chars() {
        if matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || ch.is_control() {
            out.push('-');
        } else {
            out.push(ch);
        }
    }
    let cleaned = out.trim_matches(|c: char| c == '.' || c.is_whitespace());
    if cleaned.is_empty() || cleaned == FOLDER_META_FILE_NAME {
        fallback.to_owned()
    } else {
        cleaned.to_owned()
    }
}

fn allocate_unique_snippet_filename(dir: &Path, title: &str, order: Option<i32>) -> String {
    let safe_stem = sanitize_fs_segment(title, DEFAULT_SNIPPET_FALLBACK_STEM);
    let base_stem = match order {
        Some(n) if n >= 0 => format!("{n:02}_{safe_stem}"),
        _ => safe_stem,
    };

    let candidate = format!("{base_stem}.md");
    if !dir.join(&candidate).exists() {
        return candidate;
    }

    let mut suffix = 2u32;
    loop {
        let numbered = format!("{base_stem}-{suffix}.md");
        if !dir.join(&numbered).exists() {
            return numbered;
        }
        suffix += 1;
    }
}

fn format_yaml_string(value: &str) -> String {
    let needs_quotes = value.is_empty()
        || value.starts_with(' ')
        || value.ends_with(' ')
        || matches!(
            value.as_bytes()[0],
            b'-' | b'?'
                | b':'
                | b'['
                | b']'
                | b'{'
                | b'}'
                | b'#'
                | b'&'
                | b'*'
                | b'!'
                | b'|'
                | b'>'
                | b'\''
                | b'"'
                | b'%'
                | b'@'
                | b'`'
        )
        || value.chars().any(|c| {
            c.is_control() || matches!(c, ':' | '#' | '"' | '\'' | '\\' | '\n' | '\r' | '\t')
        })
        || looks_like_yaml_non_string_scalar(value);

    if !needs_quotes {
        return value.to_owned();
    }

    let mut escaped = String::with_capacity(value.len() + 2);
    escaped.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            c if c.is_control() => {
                use std::fmt::Write as _;
                let _ = write!(escaped, "\\u{:04X}", c as u32);
            }
            c => escaped.push(c),
        }
    }
    escaped.push('"');
    escaped
}

fn looks_like_yaml_non_string_scalar(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "true" | "false" | "null" | "~" | "yes" | "no" | "on" | "off" | ".inf" | "-.inf" | ".nan"
    ) {
        return true;
    }
    value.parse::<i64>().is_ok() || value.parse::<f64>().is_ok()
}

fn path_to_posix(path: &Path) -> String {
    path.components()
        .filter_map(|comp| match comp {
            Component::Normal(seg) => Some(seg.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn parse_whitelisted_frontmatter_strips_metadata_and_keeps_exact_body() {
        let raw = "\
---
title: Git 强制同步远程分支
order: 20
enabled: true
foldclip:
  pinned_hint: false
---
git fetch --all && git reset --hard origin/main
echo {{date}}
";
        let parsed = parse_snippet_content(raw);
        assert_eq!(
            parsed.frontmatter,
            Some(SnippetFrontmatter {
                title: Some("Git 强制同步远程分支".to_owned()),
                order: Some(20),
                enabled: Some(true),
            })
        );
        assert_eq!(
            parsed.body,
            "git fetch --all && git reset --hard origin/main\necho {{date}}\n"
        );
    }

    #[test]
    fn parse_whitelisted_frontmatter_supports_crlf_and_leading_blank_line_in_body() {
        let raw = "---\r\ntitle: Hello\r\n---\r\n\r\nbody line\r\n";
        let parsed = parse_snippet_content(raw);
        assert_eq!(
            parsed.frontmatter,
            Some(SnippetFrontmatter {
                title: Some("Hello".to_owned()),
                order: None,
                enabled: None,
            })
        );
        assert_eq!(parsed.body, "\r\nbody line\r\n");
    }

    #[test]
    fn parse_non_whitelisted_frontmatter_keeps_entire_markdown_template_verbatim() {
        let raw = "\
---
title: Weekly Report
author: Alice
tags:
  - engineering
date: 2026-12-15
---
# Weekly Report
Content here.
";
        let parsed = parse_snippet_content(raw);
        assert_eq!(parsed.frontmatter, None);
        assert_eq!(parsed.body, raw);
    }

    #[test]
    fn parse_plain_horizontal_rules_and_invalid_delimiters_stay_verbatim() {
        for raw in [
            "---\n",
            "---\n---\n",
            "---\nJust a markdown section\n---\nMore text\n",
            " ---\ntitle: Indented\n---\nbody\n",
            "---\ntitle: Unclosed\nbody\n",
            "---\n- item1\n- item2\n---\nbody\n",
            "---\ntitle: 123\n---\nbody\n",
            "---\norder: \"not-an-int\"\n---\nbody\n",
            "---\nenabled: \"yes\"\n---\nbody\n",
            "---\ntitle: [broken\n---\nbody\n",
        ] {
            let parsed = parse_snippet_content(raw);
            assert_eq!(parsed.frontmatter, None, "input {raw:?}");
            assert_eq!(parsed.body, raw, "input {raw:?}");
        }
    }

    #[test]
    fn render_snippet_restraint_rule_omits_frontmatter_when_redundant() {
        let rendered = render_snippet_content(&SnippetRenderInput {
            filename: "01_个人邮箱.md",
            title: "个人邮箱",
            order: Some(1),
            enabled: true,
            body: "me@example.com\n",
        });
        assert_eq!(rendered, "me@example.com\n");

        let rendered_unordered = render_snippet_content(&SnippetRenderInput {
            filename: "email.md",
            title: "email",
            order: None,
            enabled: true,
            body: "---\nauthor: Bob\n---\nhello",
        });
        assert_eq!(rendered_unordered, "---\nauthor: Bob\n---\nhello");
    }

    #[test]
    fn render_snippet_writes_minimal_frontmatter_when_needed_and_roundtrips_special_title() {
        let rendered = render_snippet_content(&SnippetRenderInput {
            filename: "01_deploy.md",
            title: "true: #prod/deploy",
            order: Some(1),
            enabled: false,
            body: "kubectl apply -f app.yaml\n",
        });
        assert!(rendered.starts_with("---\n"));
        assert!(!rendered.contains("order: 1"));
        assert!(rendered.contains("enabled: false\n"));

        let reparsed = parse_snippet_content(&rendered);
        assert_eq!(
            reparsed.frontmatter,
            Some(SnippetFrontmatter {
                title: Some("true: #prod/deploy".to_owned()),
                order: None,
                enabled: Some(false),
            })
        );
        assert_eq!(reparsed.body, "kubectl apply -f app.yaml\n");
    }

    #[test]
    fn scan_snippets_flattens_nested_dirs_supports_uncategorized_and_dot_ancestors() {
        let temp = TempDir::new().expect("create temp dir");
        // Dot-prefixed ancestor (e.g. ~/.config/foldclip) must never trigger ignore rules.
        let sync_root = temp.path().join(".config/foldclip");
        let folder = SyncFolder::init(&sync_root).expect("init sync folder");

        fs::write(folder.snippets_dir().join("99_root_note.txt"), "root body").expect("write root");
        fs::create_dir_all(folder.snippets_dir().join("01_开发/02_Docker")).expect("mkdir nested");
        fs::write(
            folder
                .snippets_dir()
                .join("01_开发/02_Docker/01_查看日志.md"),
            "docker logs -f app",
        )
        .expect("write docker snippet");

        fs::create_dir_all(folder.snippets_dir().join("02_work")).expect("mkdir work");
        write_folder_metadata(
            &folder.snippets_dir().join("02_work"),
            &FolderMetadata {
                schema: 1,
                name: Some("工作常用".to_owned()),
                order: Some(0),
                enabled: Some(false),
            },
        )
        .expect("write folder meta");
        fs::write(
            folder.snippets_dir().join("02_work/01_个人邮箱.md"),
            "alice@company.com",
        )
        .expect("write work snippet");

        // Ignored dot-files must not show up.
        fs::write(folder.snippets_dir().join(".DS_Store"), "junk").expect("write ds store");

        let catalog = scan_snippets(&folder).expect("scan snippets");
        assert_eq!(catalog.groups.len(), 3);

        // First group: explicit order 0 from _folder.toml
        assert_eq!(catalog.groups[0].name, "工作常用");
        assert_eq!(catalog.groups[0].order, 0);
        assert!(!catalog.groups[0].enabled);
        assert_eq!(catalog.groups[0].snippet_count, 1);

        // Second group: flattened nested path 开发/Docker
        assert_eq!(catalog.groups[1].id, "snippets/01_开发/02_Docker");
        assert_eq!(catalog.groups[1].name, "开发/Docker");
        assert_eq!(catalog.groups[1].order, 2);
        assert!(catalog.groups[1].enabled);

        // Third group: virtual uncategorized group always sorted last
        assert_eq!(catalog.groups[2].id, UNCATEGORIZED_GROUP_ID);
        assert_eq!(catalog.groups[2].name, UNCATEGORIZED_GROUP_NAME);
        assert_eq!(catalog.groups[2].snippet_count, 1);

        assert_eq!(catalog.snippets.len(), 3);
        let work_snippet = catalog
            .snippets
            .iter()
            .find(|s| s.summary.title == "个人邮箱")
            .expect("find work snippet");
        assert!(!work_snippet.summary.enabled);
        assert_eq!(work_snippet.summary.group_name, "工作常用");

        let docker_snippet = catalog
            .snippets
            .iter()
            .find(|s| s.summary.title == "查看日志")
            .expect("find docker snippet");
        assert_eq!(docker_snippet.summary.group_name, "开发/Docker");
        assert_eq!(docker_snippet.body, "docker logs -f app");
    }

    #[test]
    fn scan_snippets_detects_syncthing_conflict_files_and_handles_corrupt_folder_toml() {
        let temp = TempDir::new().expect("create temp dir");
        let folder = SyncFolder::init(temp.path()).expect("init sync folder");
        let group_dir = folder.snippets_dir().join("01_ops");
        fs::create_dir_all(&group_dir).expect("create ops dir");
        fs::write(group_dir.join(FOLDER_META_FILE_NAME), "not valid = toml [")
            .expect("write corrupt toml");
        fs::write(
            group_dir.join("01_restart.sync-conflict-20261215-010203-ABCDEF.md"),
            "systemctl restart nginx",
        )
        .expect("write conflict file");

        let catalog = scan_snippets(&folder).expect("scan snippets");
        assert_eq!(catalog.groups.len(), 1);
        assert_eq!(catalog.groups[0].name, "ops");
        assert_eq!(catalog.groups[0].order, 1);
        assert!(catalog.groups[0].enabled);

        assert_eq!(catalog.snippets.len(), 1);
        assert!(catalog.snippets[0].summary.has_conflict);
    }

    #[test]
    fn snippet_group_and_snippet_crud_lifecycle_respects_restraint_rule() {
        let temp = TempDir::new().expect("create temp dir");
        let folder = SyncFolder::init(temp.path()).expect("init sync folder");

        let mut group_req = CreateSnippetGroupRequest::new("开发命令");
        group_req.order = Some(1);
        let created_group = create_snippet_group(&folder, &group_req).expect("create group");
        assert_eq!(created_group.id, "snippets/01_开发命令");
        assert_eq!(created_group.name, "开发命令");
        assert!(created_group.enabled);
        assert!(!folder
            .snippets_dir()
            .join("01_开发命令")
            .join(FOLDER_META_FILE_NAME)
            .exists());

        // Creating a snippet with matching title/order and enabled=true writes zero frontmatter.
        let mut s_req = CreateSnippetRequest::new(&created_group.id, "Git 清理", "git gc\n");
        s_req.order = Some(1);
        let s1 = create_snippet(&folder, &s_req).expect("create snippet");
        assert_eq!(
            s1.summary.relative_path,
            "snippets/01_开发命令/01_Git 清理.md"
        );
        assert_eq!(
            fs::read_to_string(folder.root().join(&s1.summary.relative_path)).expect("read raw"),
            "git gc\n"
        );

        // Creating duplicate title allocates a distinct filename while keeping clean title via frontmatter.
        let s2 = create_snippet(&folder, &s_req).expect("create duplicate snippet");
        assert_eq!(
            s2.summary.relative_path,
            "snippets/01_开发命令/01_Git 清理-2.md"
        );
        assert_eq!(s2.summary.title, "Git 清理");
        assert_eq!(s2.summary.order, 1);

        // Disable group -> writes _folder.toml; re-enable with defaults -> removes _folder.toml.
        let disabled = update_snippet_group(
            &folder,
            &created_group.id,
            &UpdateSnippetGroupRequest {
                enabled: Some(false),
                ..Default::default()
            },
        )
        .expect("disable group");
        assert!(!disabled.enabled);
        assert!(folder
            .snippets_dir()
            .join("01_开发命令")
            .join(FOLDER_META_FILE_NAME)
            .exists());

        let re_enabled = update_snippet_group(
            &folder,
            &created_group.id,
            &UpdateSnippetGroupRequest {
                enabled: Some(true),
                ..Default::default()
            },
        )
        .expect("re-enable group");
        assert!(re_enabled.enabled);
        assert_eq!(re_enabled.snippet_count, 2);
        assert!(!folder
            .snippets_dir()
            .join("01_开发命令")
            .join(FOLDER_META_FILE_NAME)
            .exists());

        // Update snippet body and enabled state, then delete it.
        let updated_s1 = update_snippet(
            &folder,
            &s1.summary.relative_path,
            &UpdateSnippetRequest {
                body: Some("git prune\n".to_owned()),
                enabled: Some(false),
                ..Default::default()
            },
        )
        .expect("update snippet");
        assert!(!updated_s1.summary.enabled);
        assert_eq!(updated_s1.body, "git prune\n");

        delete_snippet(&folder, &s1.summary.relative_path).expect("delete snippet");
        assert!(matches!(
            read_snippet(&folder, &s1.summary.relative_path),
            Err(FoldclipError::NotFound(_))
        ));

        delete_snippet_group(&folder, &created_group.id).expect("delete group");
        assert!(list_snippet_groups(&folder).expect("list").is_empty());
    }

    #[test]
    fn crud_rejects_path_traversal_and_virtual_uncategorized_mutations() {
        let temp = TempDir::new().expect("create temp dir");
        let folder = SyncFolder::init(temp.path()).expect("init sync folder");

        assert!(matches!(
            read_snippet(&folder, "snippets/../config.toml"),
            Err(FoldclipError::InvalidPath(_))
        ));
        assert!(matches!(
            read_snippet(&folder, "history/2026-12-15/abc.txt"),
            Err(FoldclipError::InvalidPath(_))
        ));
        assert!(matches!(
            delete_snippet_group(&folder, UNCATEGORIZED_GROUP_ID),
            Err(FoldclipError::InvalidPath(_))
        ));
        assert!(matches!(
            update_snippet_group(
                &folder,
                UNCATEGORIZED_GROUP_ID,
                &UpdateSnippetGroupRequest::default()
            ),
            Err(FoldclipError::InvalidPath(_))
        ));
    }
}
