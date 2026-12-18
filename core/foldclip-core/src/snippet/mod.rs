//! `Snippet` and `Snippet Group` parsing, whitelisted YAML frontmatter, and CRUD operations.

mod crud;
mod format;
mod path;
mod reorder;
mod scan;

pub(crate) use crud::create_unique_snippet_group;
pub use crud::{
    create_snippet, create_snippet_group, delete_snippet, delete_snippet_group, update_snippet,
    update_snippet_group,
};
pub use format::{
    is_supported_snippet_extension, parse_order_prefix, parse_snippet_content,
    read_folder_metadata, render_snippet_content, write_folder_metadata,
};
pub use reorder::{
    move_snippet, move_snippet_group, SnippetGroupMove, SnippetMove, SnippetMoveOutcome,
};
pub(crate) use scan::is_folder_meta_conflict;
pub use scan::{list_snippet_groups, list_snippets, read_snippet, scan_snippets};

use serde::{Deserialize, Serialize};

use crate::model::{Snippet, SnippetGroup};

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

/// Title given to a `Snippet` created from the App before the user names it. Like any other
/// title, it is what the file is renamed to on the next save; see
/// `docs/adr/0007-placeholder-snippet-filename-yields-to-title.md`.
pub const PLACEHOLDER_SNIPPET_TITLE: &str = "未命名片段";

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
