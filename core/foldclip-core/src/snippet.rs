//! `Snippet` and `Snippet Group` parsing, whitelisted YAML frontmatter, and CRUD operations.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use toml::Value;
use yaml_rust2::{Yaml, YamlEmitter, YamlLoader};

use crate::error::FoldclipError;
use crate::model::{ClipKind, Snippet, SnippetGroup, SnippetSummary};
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
pub const DEFAULT_SORT_ORDER: i32 = i32::MAX;

/// Maximum UTF-8 `Snippet` file size read into memory (10 MiB, matching the text clip cap).
const SNIPPET_READ_LIMIT_BYTES: u64 = 10 * 1024 * 1024;
/// Maximum `_folder.toml` metadata size read into memory (256 KiB).
const FOLDER_META_READ_LIMIT_BYTES: u64 = 256 * 1024;

const SUPPORTED_SNIPPET_EXTENSIONS: &[&str] = &["md", "txt"];
const DEFAULT_GROUP_FALLBACK_DIR: &str = "group";
const DEFAULT_SNIPPET_FALLBACK_STEM: &str = "snippet";

/// Optional `_folder.toml` metadata inside a `Snippet Group` directory.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SnippetGroupMetadata {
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

impl SnippetGroupMetadata {
    /// Creates default `_folder.toml` metadata (`schema = 1`, no overrides).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl Default for SnippetGroupMetadata {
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
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct SnippetFrontmatter {
    /// Optional explicit snippet title overriding the filename stem.
    pub title: Option<String>,
    /// Optional ascending sort weight overriding the filename numeric prefix.
    pub order: Option<i32>,
    /// Optional active state flag (`None` defaults to `true`).
    pub enabled: Option<bool>,
    /// Preserved raw YAML block for the whitelisted `foldclip` namespace key (if present).
    pub foldclip_yaml: Option<String>,
}

impl SnippetFrontmatter {
    /// Creates an empty [`SnippetFrontmatter`] with all fields unset.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

/// Outcome of parsing a `Snippet` file's raw UTF-8 text.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ParsedSnippetContent {
    /// Extracted whitelisted frontmatter when all strict rules pass; otherwise `None`.
    pub frontmatter: Option<SnippetFrontmatter>,
    /// Exact static paste body with whitelisted frontmatter stripped (or raw text unchanged).
    pub body: String,
}

/// Inputs for rendering a `Snippet` file following the restraint rule.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SnippetRenderInput<'a> {
    /// Target filename (e.g. `01_email.md`) used to check if title/order are already expressed.
    pub filename: &'a str,
    /// Effective display title of the snippet.
    pub title: &'a str,
    /// Effective ascending sort weight (`None` when unordered).
    pub order: Option<i32>,
    /// Whether the snippet is enabled.
    pub enabled: bool,
    /// Preserved `foldclip` frontmatter value rendered verbatim as YAML when present.
    pub foldclip_yaml: Option<&'a str>,
    /// Exact static paste body.
    pub body: &'a str,
}

/// Explicit three-state update for an optional field (`order`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum OrderUpdate {
    /// Keep the existing sort order untouched.
    #[default]
    Keep,
    /// Remove any explicit sort order (clear frontmatter/`_folder.toml` override).
    Clear,
    /// Set an explicit ascending sort order.
    Set(i32),
}

/// Full snapshot of all `Snippet Group` and `Snippet` items scanned from `snippets/`.
///
/// Any `.md`/`.txt` files that fail validation (e.g. non-UTF-8 or > 10 MiB) or Syncthing
/// `_folder.sync-conflict-*.toml` files are surfaced in `warnings` rather than aborting the scan.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SnippetCatalog {
    /// Sorted list of discovered `SnippetGroup` entries.
    pub groups: Vec<SnippetGroup>,
    /// Sorted list of discovered `Snippet` entries across all groups.
    pub snippets: Vec<Snippet>,
    /// Non-fatal scan warnings (such as `_folder.sync-conflict-*.toml` or unreadable user files).
    pub warnings: Vec<SnippetScanWarning>,
}

impl SnippetCatalog {
    /// Creates an empty [`SnippetCatalog`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

/// Non-fatal issue encountered while scanning `snippets/`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SnippetScanWarning {
    /// Path relative to the `Sync Folder` root (POSIX `/` separators).
    pub relative_path: String,
    /// Category of the warning.
    pub kind: SnippetWarningKind,
    /// Human-readable description for diagnostics or UI display.
    pub message: String,
}

/// Category of a non-fatal warning emitted by [`scan_snippets`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SnippetWarningKind {
    /// A Syncthing conflict copy of `_folder.toml` was found inside a `Snippet Group`.
    GroupMetadataConflict,
    /// A `.md` or `.txt` file could not be indexed (e.g., invalid UTF-8 or > 10 MiB).
    SkippedFile,
}

/// Request payload for creating a new `Snippet Group` under `snippets/`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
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
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            order: None,
            enabled: true,
        }
    }
}

/// Request payload for updating an existing `Snippet Group`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct UpdateSnippetGroupRequest {
    /// Optional new display name.
    pub name: Option<String>,
    /// Sort order update (`Keep`, `Clear`, or `Set(n)`).
    pub order: OrderUpdate,
    /// Optional enabled state update.
    pub enabled: Option<bool>,
}

impl UpdateSnippetGroupRequest {
    /// Creates a no-op [`UpdateSnippetGroupRequest`] ready for selective field overrides.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

/// Request payload for creating a new `Snippet` inside a `Snippet Group`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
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
    #[must_use]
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
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct UpdateSnippetRequest {
    /// Optional new snippet title.
    pub title: Option<String>,
    /// Optional new static paste body.
    pub body: Option<String>,
    /// Sort order update (`Keep`, `Clear`, or `Set(n)`).
    pub order: OrderUpdate,
    /// Optional enabled state update.
    pub enabled: Option<bool>,
}

impl UpdateSnippetRequest {
    /// Creates a no-op [`UpdateSnippetRequest`] ready for selective field overrides.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct OwningGroupContext {
    id: String,
    name: String,
    enabled: bool,
}

/// Returns `true` if `ext` (without leading dot) is a supported `Snippet` extension.
#[must_use]
pub fn is_supported_snippet_extension(ext: &str) -> bool {
    SUPPORTED_SNIPPET_EXTENSIONS
        .iter()
        .any(|candidate| ext.eq_ignore_ascii_case(candidate))
}

/// Parses an optional `<digits>_<name>` sorting prefix from a filename stem or directory name.
#[must_use]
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
#[must_use]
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

    let Ok(mut docs) = YamlLoader::load_from_str(yaml_block) else {
        return fallback();
    };
    if docs.len() != 1 {
        return fallback();
    }
    let Some(Yaml::Hash(map)) = docs.pop() else {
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
                    fm.title = Some(title);
                }
            }
            "order" => {
                let Yaml::Integer(num) = value else {
                    return fallback();
                };
                let Ok(order) = i32::try_from(num) else {
                    return fallback();
                };
                fm.order = Some(order);
            }
            "enabled" => {
                let Yaml::Boolean(enabled) = value else {
                    return fallback();
                };
                fm.enabled = Some(enabled);
            }
            "foldclip" => {
                let Some(serialized) = emit_yaml_field_suffix("foldclip", value) else {
                    return fallback();
                };
                fm.foldclip_yaml = Some(serialized);
            }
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
/// When `enabled == true`, `title` matches the filename-derived title, `order` matches (or is
/// absent alongside) the filename numeric prefix, and `foldclip_yaml` is absent, no YAML
/// frontmatter is emitted and `input.body` is returned directly.
#[must_use]
pub fn render_snippet_content(input: &SnippetRenderInput<'_>) -> String {
    let (filename_order, filename_title) = parse_snippet_filename(input.filename);

    let needs_title = input.title != filename_title;
    let explicit_order_to_write = match (input.order, filename_order) {
        (Some(order), Some(file_order)) if order == file_order => None,
        (Some(order), _) => Some(order),
        (None, _) => None,
    };
    let needs_order = explicit_order_to_write.is_some();
    let needs_enabled = !input.enabled;
    let foldclip_yaml = input.foldclip_yaml.filter(|s| !s.trim().is_empty());
    let needs_foldclip = foldclip_yaml.is_some();

    if !needs_title && !needs_order && !needs_enabled && !needs_foldclip {
        return input.body.to_owned();
    }

    let mut out = String::from("---\n");
    if needs_title {
        out.push_str("title: ");
        out.push_str(&format_yaml_string(input.title));
        out.push('\n');
    }
    if let Some(order) = explicit_order_to_write {
        let _ = writeln!(out, "order: {order}");
    }
    if needs_enabled {
        out.push_str("enabled: false\n");
    }
    if let Some(raw_foldclip) = foldclip_yaml {
        append_yaml_key_value(&mut out, "foldclip", raw_foldclip);
    }
    out.push_str("---\n");
    out.push_str(input.body);
    out
}

/// Reads optional `_folder.toml` inside `dir`, falling back to defaults on malformed fields.
///
/// # Errors
///
/// Returns [`FoldclipError::Io`] if reading an existing `_folder.toml` fails,
/// [`FoldclipError::PayloadTooLarge`] if `_folder.toml` exceeds 256 KiB, or
/// [`FoldclipError::InvalidUtf8`] if `_folder.toml` is not valid UTF-8.
pub fn read_folder_metadata(dir: &Path) -> Result<Option<SnippetGroupMetadata>, FoldclipError> {
    let path = dir.join(FOLDER_META_FILE_NAME);
    let raw = match read_bounded_utf8_file(&path, FOLDER_META_READ_LIMIT_BYTES, ClipKind::Text) {
        Ok(content) => content,
        Err(FoldclipError::Io(err)) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };

    let Ok(Value::Table(table)) = toml::from_str::<Value>(&raw) else {
        return Ok(Some(SnippetGroupMetadata::default()));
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

    Ok(Some(SnippetGroupMetadata {
        schema,
        name,
        order,
        enabled,
    }))
}

/// Atomically writes `_folder.toml` inside `dir`.
///
/// # Errors
///
/// Returns [`FoldclipError::SnippetGroupMetadataSerialize`] if TOML serialization fails, or
/// [`FoldclipError::Io`] / [`FoldclipError::InvalidPath`] on filesystem write failure.
pub fn write_folder_metadata(
    dir: &Path,
    metadata: &SnippetGroupMetadata,
) -> Result<(), FoldclipError> {
    let rendered =
        toml::to_string_pretty(metadata).map_err(FoldclipError::SnippetGroupMetadataSerialize)?;
    atomic_write(&dir.join(FOLDER_META_FILE_NAME), rendered.as_bytes())
}

/// Scans `snippets/` in `folder` and returns sorted `SnippetGroup` and `Snippet` entries.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidPath`] if `<Sync Folder>/snippets` exists as a non-directory,
/// or [`FoldclipError::Io`] if directory traversal fails. Individual unreadable `.md`/`.txt` files
/// and `_folder.sync-conflict-*.toml` files are recorded in `SnippetCatalog::warnings`.
pub fn scan_snippets(folder: &SyncFolder) -> Result<SnippetCatalog, FoldclipError> {
    scan_snippets_with_mode(folder, ScanMode::Full)
}

/// Lists all discovered `Snippet Group` entries under `snippets/` without reading snippet bodies.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidPath`] if `<Sync Folder>/snippets` exists as a non-directory,
/// or [`FoldclipError::Io`] if directory traversal fails.
pub fn list_snippet_groups(folder: &SyncFolder) -> Result<Vec<SnippetGroup>, FoldclipError> {
    Ok(scan_snippets_with_mode(folder, ScanMode::GroupsOnly)?.groups)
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
/// [`FoldclipError::NotFound`] if the file does not exist, [`FoldclipError::PayloadTooLarge`] if
/// the file exceeds 10 MiB, [`FoldclipError::InvalidUtf8`] if the file is not valid UTF-8, or
/// [`FoldclipError::Io`] on underlying I/O failure.
pub fn read_snippet(folder: &SyncFolder, relative_path: &str) -> Result<Snippet, FoldclipError> {
    let normalized_rel = normalize_snippet_relative_path(relative_path)?;
    let full_path = folder.root().join(&normalized_rel);
    if !full_path.is_file() {
        return Err(FoldclipError::NotFound(format!(
            "snippet not found: {normalized_rel}"
        )));
    }

    let owning = resolve_owning_group_for_file(folder, &normalized_rel)?;
    load_snippet_file(&full_path, &normalized_rel, &owning)
}

/// Creates a new `Snippet Group` directory under `snippets/`.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidInput`] if `request.name` is blank,
/// [`FoldclipError::InvalidPath`] if the sanitized directory name would be ignored by scanners,
/// [`FoldclipError::AlreadyExists`] if the target directory already exists, or
/// [`FoldclipError::Io`] / [`FoldclipError::SnippetGroupMetadataSerialize`] on persistence failure.
pub fn create_snippet_group(
    folder: &SyncFolder,
    request: &CreateSnippetGroupRequest,
) -> Result<SnippetGroup, FoldclipError> {
    let trimmed_name = require_non_blank(&request.name, "snippet group name")?;
    let safe_stem = sanitize_fs_segment(trimmed_name, DEFAULT_GROUP_FALLBACK_DIR);
    let dir_segment = format_prefixed_name(request.order, &safe_stem);

    let rel_to_sync_folder = format!("{SNIPPETS_DIR_NAME}/{dir_segment}");
    if should_ignore_path(Path::new(&rel_to_sync_folder)) {
        return Err(FoldclipError::InvalidPath(format!(
            "generated snippet group directory would be ignored: {rel_to_sync_folder}"
        )));
    }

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
    if let Some(meta) = build_group_metadata_override(
        trimmed_name,
        &default_name,
        request.order,
        default_order,
        request.enabled,
    ) {
        write_folder_metadata(&dir_path, &meta)?;
    }

    Ok(SnippetGroup {
        id: rel_to_sync_folder,
        name: trimmed_name.to_owned(),
        dir_name: dir_segment,
        order: request
            .order
            .or(default_order)
            .unwrap_or(DEFAULT_SORT_ORDER),
        enabled: request.enabled,
        snippet_count: 0,
    })
}

/// Updates metadata (`_folder.toml`) for an existing `Snippet Group`.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidInput`] for the virtual uncategorized group or blank names,
/// [`FoldclipError::InvalidPath`] for malformed or ignored group IDs,
/// [`FoldclipError::NotFound`] if the group directory does not exist, or
/// [`FoldclipError::Io`] / [`FoldclipError::SnippetGroupMetadataSerialize`] on failure.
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
        Some(raw) => require_non_blank(raw, "snippet group name")?.to_owned(),
        None => existing_meta
            .name
            .clone()
            .unwrap_or_else(|| default_name.clone()),
    };

    let next_order = match request.order {
        OrderUpdate::Keep => existing_meta.order.or(default_order),
        OrderUpdate::Clear => None,
        OrderUpdate::Set(order) => Some(order),
    };

    let next_enabled = request
        .enabled
        .unwrap_or_else(|| existing_meta.enabled.unwrap_or(true));

    let meta_path = dir_path.join(FOLDER_META_FILE_NAME);
    if let Some(meta) = build_group_metadata_override(
        &next_name,
        &default_name,
        next_order,
        default_order,
        next_enabled,
    ) {
        write_folder_metadata(&dir_path, &meta)?;
    } else if meta_path.exists() {
        let mut updated_meta = existing_meta;
        updated_meta.schema = CURRENT_FOLDER_META_SCHEMA;
        updated_meta.name = None;
        updated_meta.order = None;
        updated_meta.enabled = None;
        write_folder_metadata(&dir_path, &updated_meta)?;
    }

    let canonical_id = format!("{SNIPPETS_DIR_NAME}/{dir_rel_under_snippets}");
    let effective_enabled = resolve_group_enabled_chain(folder, &dir_rel_under_snippets)?;
    let snippet_count = count_direct_snippets_in_dir(&dir_path, &canonical_id)?;
    Ok(SnippetGroup {
        id: canonical_id,
        name: next_name,
        dir_name: dir_rel_under_snippets,
        order: next_order.or(default_order).unwrap_or(DEFAULT_SORT_ORDER),
        enabled: effective_enabled,
        snippet_count,
    })
}

/// Deletes an existing `Snippet Group` directory and all its files from `snippets/`.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidInput`] for the virtual uncategorized group,
/// [`FoldclipError::InvalidPath`] for invalid IDs, [`FoldclipError::NotFound`] if the directory
/// does not exist, or [`FoldclipError::Io`] on removal failure.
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
/// Returns [`FoldclipError::InvalidInput`] if `request.title` is blank,
/// [`FoldclipError::InvalidPath`] if `group_id` is malformed or ignored,
/// [`FoldclipError::NotFound`] if the target group directory does not exist, or
/// [`FoldclipError::Io`] on filesystem write failure.
pub fn create_snippet(
    folder: &SyncFolder,
    request: &CreateSnippetRequest,
) -> Result<Snippet, FoldclipError> {
    let trimmed_title = require_non_blank(&request.title, "snippet title")?;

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

    let filename = allocate_unique_snippet_filename(&target_dir, trimmed_title, request.order)?;
    let rendered = render_snippet_content(&SnippetRenderInput {
        filename: &filename,
        title: trimmed_title,
        order: request.order,
        enabled: request.enabled,
        foldclip_yaml: None,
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
/// Returns [`FoldclipError::InvalidInput`] for blank titles, [`FoldclipError::InvalidPath`] for
/// malformed paths, [`FoldclipError::NotFound`] if the target snippet does not exist,
/// [`FoldclipError::PayloadTooLarge`] / [`FoldclipError::InvalidUtf8`] on invalid existing payload,
/// or [`FoldclipError::Io`] on filesystem I/O failure.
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

    let raw = read_bounded_utf8_file(&full_path, SNIPPET_READ_LIMIT_BYTES, ClipKind::Text)?;
    let parsed = parse_snippet_content(&raw);
    let filename = Path::new(&normalized_rel)
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| FoldclipError::InvalidPath(format!("invalid filename: {normalized_rel}")))?;
    let (filename_order, filename_title) = parse_snippet_filename(filename);

    let next_title = match &request.title {
        Some(title) => require_non_blank(title, "snippet title")?.to_owned(),
        None => parsed
            .frontmatter
            .as_ref()
            .and_then(|fm| fm.title.clone())
            .unwrap_or(filename_title),
    };

    let existing_explicit_order = parsed
        .frontmatter
        .as_ref()
        .and_then(|fm| fm.order)
        .or(filename_order);
    let next_order = match request.order {
        OrderUpdate::Keep => existing_explicit_order,
        OrderUpdate::Clear => None,
        OrderUpdate::Set(order) => Some(order),
    };

    let existing_own_enabled = parsed
        .frontmatter
        .as_ref()
        .and_then(|fm| fm.enabled)
        .unwrap_or(true);
    let next_enabled = request.enabled.unwrap_or(existing_own_enabled);
    let next_body = request.body.as_deref().unwrap_or(&parsed.body);
    let foldclip_yaml = parsed
        .frontmatter
        .as_ref()
        .and_then(|fm| fm.foldclip_yaml.as_deref());

    let mut target_rel = normalized_rel.clone();
    let mut target_full_path = full_path.clone();

    // If the user clears the order on a file whose filename has a numeric prefix (e.g. `01_foo.md`),
    // rename away the numeric prefix when possible so the cleared order persists across re-scans.
    if matches!(request.order, OrderUpdate::Clear) && filename_order.is_some() {
        if let Some(parent_dir) = full_path.parent() {
            let ext = Path::new(filename)
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("md");
            let unprefixed_name = allocate_unique_snippet_filename_with_ext(
                parent_dir,
                &next_title,
                None,
                ext,
                Some(filename),
            )?;
            if unprefixed_name != filename {
                target_rel = match normalized_rel.rsplit_once('/') {
                    Some((prefix, _)) => format!("{prefix}/{unprefixed_name}"),
                    None => unprefixed_name,
                };
                target_full_path = folder.root().join(&target_rel);
            }
        }
    }

    let target_filename = Path::new(&target_rel)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(filename);

    let rendered = render_snippet_content(&SnippetRenderInput {
        filename: target_filename,
        title: &next_title,
        order: next_order,
        enabled: next_enabled,
        foldclip_yaml,
        body: next_body,
    });

    atomic_write(&target_full_path, rendered.as_bytes())?;
    if target_full_path != full_path {
        let _ = fs::remove_file(&full_path);
    }

    let owning = resolve_owning_group_for_file(folder, &target_rel)?;
    let parsed_after = parse_snippet_content(&rendered);
    Ok(build_snippet_from_parsed(
        target_filename,
        &target_rel,
        &owning,
        parsed_after,
    ))
}

/// Deletes an existing `Snippet` file from disk.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidPath`] if `relative_path` is malformed,
/// [`FoldclipError::NotFound`] if the file does not exist, or [`FoldclipError::Io`] on removal failure.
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScanMode {
    Full,
    GroupsOnly,
}

fn scan_snippets_with_mode(
    folder: &SyncFolder,
    mode: ScanMode,
) -> Result<SnippetCatalog, FoldclipError> {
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

    let mut catalog = SnippetCatalog::default();
    scan_directory(&snippets_root, &snippets_root, true, mode, &mut catalog)?;

    catalog.groups.sort_by(|a, b| {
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

    catalog.snippets.sort_by(|a, b| {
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

    Ok(catalog)
}

fn scan_directory(
    snippets_root: &Path,
    current_dir: &Path,
    parent_enabled: bool,
    mode: ScanMode,
    catalog: &mut SnippetCatalog,
) -> Result<(), FoldclipError> {
    let dir_rel_under_snippets = current_dir
        .strip_prefix(snippets_root)
        .map_err(|_| FoldclipError::InvalidPath("directory escaped snippets root".to_owned()))?;
    let is_root = dir_rel_under_snippets.as_os_str().is_empty();

    let folder_meta = if is_root {
        None
    } else {
        read_folder_metadata(current_dir).unwrap_or_else(|err| {
            let rel_meta = format!(
                "{SNIPPETS_DIR_NAME}/{}/{}",
                path_to_posix(dir_rel_under_snippets),
                FOLDER_META_FILE_NAME
            );
            catalog.warnings.push(SnippetScanWarning {
                relative_path: rel_meta,
                kind: SnippetWarningKind::SkippedFile,
                message: err.to_string(),
            });
            Some(SnippetGroupMetadata::default())
        })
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
            DEFAULT_SORT_ORDER,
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
            .unwrap_or(DEFAULT_SORT_ORDER);
        (
            format!("{SNIPPETS_DIR_NAME}/{dir_rel_posix}"),
            name,
            dir_rel_posix,
            order,
        )
    };

    let entries = collect_visible_entries(current_dir, &dir_name, is_root)?;

    let mut child_dirs = Vec::new();
    let mut snippet_count = 0usize;

    for (name, entry_path, file_type) in entries {
        if file_type.is_dir() {
            child_dirs.push(entry_path);
            continue;
        }
        if !file_type.is_file() || name == FOLDER_META_FILE_NAME {
            continue;
        }

        let rel_to_sync_folder = if is_root {
            format!("{SNIPPETS_DIR_NAME}/{name}")
        } else {
            format!("{SNIPPETS_DIR_NAME}/{dir_name}/{name}")
        };

        if is_folder_meta_conflict(&name) {
            catalog.warnings.push(SnippetScanWarning {
                relative_path: rel_to_sync_folder,
                kind: SnippetWarningKind::GroupMetadataConflict,
                message: "Syncthing conflict copy detected for _folder.toml".to_owned(),
            });
            continue;
        }

        if !has_supported_snippet_extension(&entry_path) {
            continue;
        }

        if mode == ScanMode::GroupsOnly {
            snippet_count += 1;
            continue;
        }

        let owning = OwningGroupContext {
            id: group_id.clone(),
            name: group_name.clone(),
            enabled: effective_enabled,
        };
        match load_snippet_file(&entry_path, &rel_to_sync_folder, &owning) {
            Ok(snippet) => {
                snippet_count += 1;
                catalog.snippets.push(snippet);
            }
            Err(err) => {
                catalog.warnings.push(SnippetScanWarning {
                    relative_path: rel_to_sync_folder,
                    kind: SnippetWarningKind::SkippedFile,
                    message: err.to_string(),
                });
            }
        }
    }

    let is_top_level_subdir = !is_root && dir_rel_under_snippets.components().count() == 1;
    let should_emit_group = if is_root {
        snippet_count > 0
    } else {
        snippet_count > 0 || folder_meta.is_some() || (is_top_level_subdir && child_dirs.is_empty())
    };

    if should_emit_group {
        catalog.groups.push(SnippetGroup {
            id: group_id,
            name: group_name,
            dir_name,
            order: group_order,
            enabled: effective_enabled,
            snippet_count,
        });
    }

    for child_dir in child_dirs {
        scan_directory(snippets_root, &child_dir, effective_enabled, mode, catalog)?;
    }

    Ok(())
}

fn collect_visible_entries(
    dir: &Path,
    dir_rel_posix: &str,
    is_root: bool,
) -> Result<Vec<(String, PathBuf, fs::FileType)>, FoldclipError> {
    let mut entries = Vec::new();
    for entry_res in fs::read_dir(dir)? {
        let entry = entry_res?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let entry_path = entry.path();
        let rel_to_sync_folder = if is_root {
            PathBuf::from(SNIPPETS_DIR_NAME).join(&name)
        } else {
            PathBuf::from(SNIPPETS_DIR_NAME)
                .join(dir_rel_posix)
                .join(&name)
        };
        if should_ignore_path(&rel_to_sync_folder) {
            continue;
        }
        let file_type = entry.file_type()?;
        entries.push((name, entry_path, file_type));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(entries)
}

fn count_direct_snippets_in_dir(
    dir: &Path,
    canonical_group_id: &str,
) -> Result<usize, FoldclipError> {
    let dir_rel_posix = canonical_group_id
        .strip_prefix(&format!("{SNIPPETS_DIR_NAME}/"))
        .unwrap_or_default();
    let entries = collect_visible_entries(dir, dir_rel_posix, dir_rel_posix.is_empty())?;
    Ok(entries
        .into_iter()
        .filter(|(name, path, ft)| {
            ft.is_file() && name != FOLDER_META_FILE_NAME && has_supported_snippet_extension(path)
        })
        .count())
}

fn has_supported_snippet_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(is_supported_snippet_extension)
}

pub(crate) fn is_folder_meta_conflict(filename: &str) -> bool {
    filename.starts_with("_folder.sync-conflict-") && filename.ends_with(".toml")
}

fn load_snippet_file(
    full_path: &Path,
    relative_path_posix: &str,
    owning: &OwningGroupContext,
) -> Result<Snippet, FoldclipError> {
    let raw = read_bounded_utf8_file(full_path, SNIPPET_READ_LIMIT_BYTES, ClipKind::Text)?;
    let parsed = parse_snippet_content(&raw);
    let filename = full_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| {
            FoldclipError::InvalidPath(format!("invalid snippet filename: {relative_path_posix}"))
        })?;
    Ok(build_snippet_from_parsed(
        filename,
        relative_path_posix,
        owning,
        parsed,
    ))
}

fn build_snippet_from_parsed(
    filename: &str,
    relative_path_posix: &str,
    owning: &OwningGroupContext,
    parsed: ParsedSnippetContent,
) -> Snippet {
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
        .unwrap_or(DEFAULT_SORT_ORDER);
    let own_enabled = parsed
        .frontmatter
        .as_ref()
        .and_then(|fm| fm.enabled)
        .unwrap_or(true);

    let has_conflict = is_syncthing_conflict(Path::new(relative_path_posix));

    Snippet {
        summary: SnippetSummary {
            id: relative_path_posix.to_owned(),
            group_id: owning.id.clone(),
            group_name: owning.name.clone(),
            title,
            order,
            enabled: owning.enabled && own_enabled,
            relative_path: relative_path_posix.to_owned(),
            has_conflict,
        },
        body: parsed.body,
    }
}

fn resolve_owning_group_for_file(
    folder: &SyncFolder,
    normalized_rel: &str,
) -> Result<OwningGroupContext, FoldclipError> {
    let under_snippets = normalized_rel
        .strip_prefix(&format!("{SNIPPETS_DIR_NAME}/"))
        .ok_or_else(|| {
            FoldclipError::InvalidPath(format!("outside snippets/: {normalized_rel}"))
        })?;

    let Some((dir_rel_posix, _)) = under_snippets.rsplit_once('/') else {
        return Ok(OwningGroupContext {
            id: UNCATEGORIZED_GROUP_ID.to_owned(),
            name: UNCATEGORIZED_GROUP_NAME.to_owned(),
            enabled: true,
        });
    };

    let (enabled, leaf_meta) = resolve_group_chain_meta(folder, dir_rel_posix)?;
    let (_, default_name) = default_group_order_and_name(dir_rel_posix);
    let group_name = leaf_meta.and_then(|m| m.name).unwrap_or(default_name);
    let group_id = format!("{SNIPPETS_DIR_NAME}/{dir_rel_posix}");
    Ok(OwningGroupContext {
        id: group_id,
        name: group_name,
        enabled,
    })
}

fn resolve_group_enabled_chain(
    folder: &SyncFolder,
    dir_rel_posix: &str,
) -> Result<bool, FoldclipError> {
    Ok(resolve_group_chain_meta(folder, dir_rel_posix)?.0)
}

fn resolve_group_chain_meta(
    folder: &SyncFolder,
    dir_rel_posix: &str,
) -> Result<(bool, Option<SnippetGroupMetadata>), FoldclipError> {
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
    Ok((enabled, leaf_meta))
}

fn read_bounded_utf8_file(
    path: &Path,
    max_bytes: u64,
    kind: ClipKind,
) -> Result<String, FoldclipError> {
    let file = File::open(path)?;
    let byte_size = file.metadata()?.len();
    if byte_size > max_bytes {
        return Err(FoldclipError::PayloadTooLarge {
            kind,
            byte_size,
            max_bytes,
        });
    }
    let mut content = String::new();
    let bytes_read = file
        .take(max_bytes + 1)
        .read_to_string(&mut content)
        .map_err(|err| {
            if err.kind() == io::ErrorKind::InvalidData {
                FoldclipError::InvalidUtf8 {
                    path: path.to_path_buf(),
                    source: err,
                }
            } else {
                FoldclipError::Io(err)
            }
        })?;
    if (bytes_read as u64) > max_bytes {
        return Err(FoldclipError::PayloadTooLarge {
            kind,
            byte_size: bytes_read as u64,
            max_bytes,
        });
    }
    Ok(content)
}

fn build_group_metadata_override(
    name: &str,
    default_name: &str,
    order: Option<i32>,
    default_order: Option<i32>,
    enabled: bool,
) -> Option<SnippetGroupMetadata> {
    let needs_name = name != default_name;
    let needs_order = match order {
        Some(o) => default_order != Some(o),
        None => default_order.is_some(),
    };
    let needs_enabled = !enabled;

    if !needs_name && !needs_order && !needs_enabled {
        return None;
    }

    Some(SnippetGroupMetadata {
        schema: CURRENT_FOLDER_META_SCHEMA,
        name: needs_name.then(|| name.to_owned()),
        order: needs_order.then_some(order).flatten(),
        enabled: needs_enabled.then_some(false),
    })
}

fn require_non_blank<'a>(raw: &'a str, label: &str) -> Result<&'a str, FoldclipError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(FoldclipError::InvalidInput(format!(
            "{label} cannot be empty"
        )));
    }
    Ok(trimmed)
}

fn format_prefixed_name(order: Option<i32>, stem: &str) -> String {
    match order {
        Some(n) if n >= 0 => format!("{n:02}_{stem}"),
        _ => stem.to_owned(),
    }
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
    let mut effective_order = None;
    for segment in dir_rel_posix.split('/') {
        let (order, clean) = parse_order_prefix(segment);
        if order.is_some() {
            effective_order = order;
        }
        parts.push(clean);
    }
    (effective_order, parts.join("/"))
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
        return Err(FoldclipError::InvalidInput(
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
    let rel_to_sync_folder = format!("{SNIPPETS_DIR_NAME}/{}", under_snippets.join("/"));
    if should_ignore_path(Path::new(&rel_to_sync_folder)) {
        return Err(FoldclipError::InvalidPath(format!(
            "ignored directory cannot be used as a snippet group: {rel_to_sync_folder}"
        )));
    }
    Ok(under_snippets.join("/"))
}

fn validate_relative_segments(raw_path: &str) -> Result<Vec<&str>, FoldclipError> {
    if raw_path.is_empty()
        || raw_path.trim() != raw_path
        || raw_path.contains('\\')
        || raw_path.starts_with('/')
    {
        return Err(FoldclipError::InvalidPath(format!(
            "invalid relative path: {raw_path}"
        )));
    }
    let mut segments = Vec::new();
    for segment in raw_path.split('/') {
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
    if cleaned.is_empty()
        || cleaned == FOLDER_META_FILE_NAME
        || should_ignore_path(Path::new(cleaned))
    {
        fallback.to_owned()
    } else {
        cleaned.to_owned()
    }
}

fn allocate_unique_snippet_filename(
    dir: &Path,
    title: &str,
    order: Option<i32>,
) -> Result<String, FoldclipError> {
    allocate_unique_snippet_filename_with_ext(dir, title, order, "md", None)
}

fn allocate_unique_snippet_filename_with_ext(
    dir: &Path,
    title: &str,
    order: Option<i32>,
    ext: &str,
    exclude_existing: Option<&str>,
) -> Result<String, FoldclipError> {
    let safe_stem = sanitize_fs_segment(title, DEFAULT_SNIPPET_FALLBACK_STEM);
    let base_stem = format_prefixed_name(order, &safe_stem);

    let mut existing = BTreeSet::new();
    for entry_res in fs::read_dir(dir)? {
        let entry = entry_res?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if exclude_existing == Some(name.as_str()) {
            continue;
        }
        existing.insert(name);
    }

    let candidate = format!("{base_stem}.{ext}");
    if !existing.contains(&candidate) && !should_ignore_path(Path::new(&candidate)) {
        return Ok(candidate);
    }

    let mut suffix = 2u32;
    loop {
        let numbered = format!("{base_stem}-{suffix}.{ext}");
        if !existing.contains(&numbered) && !should_ignore_path(Path::new(&numbered)) {
            return Ok(numbered);
        }
        suffix += 1;
    }
}

fn emit_yaml_field_suffix(key: &str, value: Yaml) -> Option<String> {
    let mut wrapper = yaml_rust2::yaml::Hash::new();
    wrapper.insert(Yaml::String(key.to_owned()), value);
    let mut out = String::new();
    let mut emitter = YamlEmitter::new(&mut out);
    emitter.dump(&Yaml::Hash(wrapper)).ok()?;
    let without_doc = out.strip_prefix("---\n").unwrap_or(&out);
    let prefix = format!("{key}:");
    let suffix = without_doc.strip_prefix(&prefix)?;
    Some(suffix.trim_end_matches('\n').to_owned())
}

fn append_yaml_key_value(out: &mut String, key: &str, raw_value: &str) {
    if raw_value.starts_with('\n') || raw_value.starts_with(' ') {
        let _ = writeln!(out, "{key}:{raw_value}");
    } else if raw_value.contains('\n') || raw_value.contains(':') {
        let _ = writeln!(out, "{key}:");
        for line in raw_value.lines() {
            let _ = writeln!(out, "  {line}");
        }
    } else {
        let _ = writeln!(out, "{key}: {raw_value}");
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
                let _ = write!(escaped, "\\u{:04X}", u32::from(c));
            }
            c => escaped.push(c),
        }
    }
    escaped.push('"');
    escaped
}

fn looks_like_yaml_non_string_scalar(value: &str) -> bool {
    let Ok(docs) = YamlLoader::load_from_str(value) else {
        return true;
    };
    !matches!(docs.as_slice(), [Yaml::String(_)])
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
        let fm = parsed.frontmatter.expect("frontmatter should be parsed");
        assert_eq!(fm.title.as_deref(), Some("Git 强制同步远程分支"));
        assert_eq!(fm.order, Some(20));
        assert_eq!(fm.enabled, Some(true));
        assert!(fm.foldclip_yaml.is_some());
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
                foldclip_yaml: None,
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
            foldclip_yaml: None,
            body: "me@example.com\n",
        });
        assert_eq!(rendered, "me@example.com\n");

        let rendered_unordered = render_snippet_content(&SnippetRenderInput {
            filename: "email.md",
            title: "email",
            order: None,
            enabled: true,
            foldclip_yaml: None,
            body: "---\nauthor: Bob\n---\nhello",
        });
        assert_eq!(rendered_unordered, "---\nauthor: Bob\n---\nhello");
    }

    #[test]
    fn render_snippet_writes_minimal_frontmatter_when_needed_and_roundtrips_yaml_scalars() {
        for special_title in ["true: #prod/deploy", "0x10", "0o77", "+.inf", ".NaN"] {
            let rendered = render_snippet_content(&SnippetRenderInput {
                filename: "01_deploy.md",
                title: special_title,
                order: Some(1),
                enabled: false,
                foldclip_yaml: None,
                body: "kubectl apply -f app.yaml\n",
            });
            assert!(rendered.starts_with("---\n"));
            assert!(!rendered.contains("order: 1"));
            assert!(rendered.contains("enabled: false\n"));

            let reparsed = parse_snippet_content(&rendered);
            assert_eq!(
                reparsed.frontmatter,
                Some(SnippetFrontmatter {
                    title: Some(special_title.to_owned()),
                    order: None,
                    enabled: Some(false),
                    foldclip_yaml: None,
                }),
                "title {special_title:?}"
            );
            assert_eq!(reparsed.body, "kubectl apply -f app.yaml\n");
        }
    }

    #[test]
    fn render_snippet_never_emits_empty_frontmatter_when_order_cleared_on_prefixed_file() {
        let rendered = render_snippet_content(&SnippetRenderInput {
            filename: "01_email.md",
            title: "email",
            order: None,
            enabled: true,
            foldclip_yaml: None,
            body: "me@example.com\n",
        });
        assert_eq!(rendered, "me@example.com\n");
    }

    #[test]
    fn update_snippet_preserves_foldclip_namespace_and_clears_numeric_prefix_order() {
        let temp = TempDir::new().expect("create temp dir");
        let folder = SyncFolder::init(temp.path()).expect("init sync folder");
        let group = create_snippet_group(&folder, &CreateSnippetGroupRequest::new("ops"))
            .expect("create group");

        let rel = format!("{}/01_deploy.md", group.id);
        let raw = "\
---
title: Deploy Prod
foldclip:
  shortcut_hint: p1
---
kubectl apply
";
        atomic_write(&folder.root().join(&rel), raw.as_bytes()).expect("write seed");

        let updated = update_snippet(
            &folder,
            &rel,
            &UpdateSnippetRequest {
                body: Some("helm upgrade\n".to_owned()),
                order: OrderUpdate::Clear,
                ..UpdateSnippetRequest::new()
            },
        )
        .expect("update snippet");

        assert_eq!(updated.summary.order, DEFAULT_SORT_ORDER);
        assert_eq!(updated.summary.title, "Deploy Prod");
        assert_eq!(updated.body, "helm upgrade\n");
        assert_ne!(updated.summary.relative_path, rel);

        let on_disk =
            fs::read_to_string(folder.root().join(&updated.summary.relative_path)).expect("read");
        let reparsed = parse_snippet_content(&on_disk);
        let fm = reparsed.frontmatter.expect("frontmatter preserved");
        assert!(fm.foldclip_yaml.is_some());
    }

    #[test]
    fn scan_snippets_flattens_nested_dirs_preserves_parent_order_and_dot_ancestors() {
        let temp = TempDir::new().expect("create temp dir");
        // Dot-prefixed ancestor (e.g. ~/.config/foldclip) must never trigger ignore rules.
        let sync_root = temp.path().join(".config/foldclip");
        let folder = SyncFolder::init(&sync_root).expect("init sync folder");

        fs::write(folder.snippets_dir().join("99_root_note.txt"), "root body").expect("write root");
        fs::create_dir_all(folder.snippets_dir().join("01_开发/Docker")).expect("mkdir nested");
        fs::write(
            folder.snippets_dir().join("01_开发/Docker/01_查看日志.md"),
            "docker logs -f app",
        )
        .expect("write docker snippet");

        fs::create_dir_all(folder.snippets_dir().join("02_work")).expect("mkdir work");
        write_folder_metadata(
            &folder.snippets_dir().join("02_work"),
            &SnippetGroupMetadata {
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

        // Second group: flattened nested path 开发/Docker inherits ancestor order 1
        assert_eq!(catalog.groups[1].id, "snippets/01_开发/Docker");
        assert_eq!(catalog.groups[1].name, "开发/Docker");
        assert_eq!(catalog.groups[1].order, 1);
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
    fn scan_snippets_detects_conflicts_and_tolerates_corrupt_meta_and_non_utf8_files() {
        let temp = TempDir::new().expect("create temp dir");
        let folder = SyncFolder::init(temp.path()).expect("init sync folder");
        let group_dir = folder.snippets_dir().join("01_ops");
        fs::create_dir_all(&group_dir).expect("create ops dir");
        fs::write(group_dir.join(FOLDER_META_FILE_NAME), "not valid = toml [")
            .expect("write corrupt toml");
        fs::write(
            group_dir.join("_folder.sync-conflict-20261215-010203-ABCDEF.toml"),
            "schema = 1\nname = \"ops-conflict\"\n",
        )
        .expect("write folder conflict");
        fs::write(
            group_dir.join("01_restart.sync-conflict-20261215-010203-ABCDEF.md"),
            "systemctl restart nginx",
        )
        .expect("write conflict file");
        fs::write(group_dir.join("02_invalid_utf8.txt"), [0xFF, 0xFE, 0x00])
            .expect("write non-utf8");

        let catalog = scan_snippets(&folder).expect("scan snippets should tolerate bad files");
        assert_eq!(catalog.groups.len(), 1);
        assert_eq!(catalog.groups[0].name, "ops");
        assert_eq!(catalog.groups[0].order, 1);
        assert!(catalog.groups[0].enabled);

        assert_eq!(catalog.snippets.len(), 1);
        assert!(catalog.snippets[0].summary.has_conflict);

        assert_eq!(catalog.warnings.len(), 2);
        assert!(catalog
            .warnings
            .iter()
            .any(|w| w.kind == SnippetWarningKind::GroupMetadataConflict));
        assert!(catalog
            .warnings
            .iter()
            .any(|w| w.kind == SnippetWarningKind::SkippedFile));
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

        // Disable group -> writes _folder.toml; re-enable -> clears overrides without deleting existing file.
        let disabled = update_snippet_group(
            &folder,
            &created_group.id,
            &UpdateSnippetGroupRequest {
                enabled: Some(false),
                ..UpdateSnippetGroupRequest::new()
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
                ..UpdateSnippetGroupRequest::new()
            },
        )
        .expect("re-enable group");
        assert!(re_enabled.enabled);
        assert_eq!(re_enabled.snippet_count, 2);

        // Update snippet body and enabled state, then delete it.
        let updated_s1 = update_snippet(
            &folder,
            &s1.summary.relative_path,
            &UpdateSnippetRequest {
                body: Some("git prune\n".to_owned()),
                enabled: Some(false),
                ..UpdateSnippetRequest::new()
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
    fn crud_rejects_path_traversal_ignored_names_and_virtual_uncategorized_mutations() {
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
            Err(FoldclipError::InvalidInput(_))
        ));
        assert!(matches!(
            update_snippet_group(
                &folder,
                UNCATEGORIZED_GROUP_ID,
                &UpdateSnippetGroupRequest::new()
            ),
            Err(FoldclipError::InvalidInput(_))
        ));

        // Ignored OS filenames like Thumbs.db are sanitized away rather than creating a ghost group.
        let created = create_snippet_group(&folder, &CreateSnippetGroupRequest::new("Thumbs.db"))
            .expect("sanitized group should be scannable");
        assert_eq!(created.dir_name, DEFAULT_GROUP_FALLBACK_DIR);
        assert_eq!(list_snippet_groups(&folder).expect("list").len(), 1);
    }
}
