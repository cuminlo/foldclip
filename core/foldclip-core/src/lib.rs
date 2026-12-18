//! Core storage protocol, domain models, and sync-safe primitives for Foldclip.

pub mod clip;
pub mod clip_scan;
pub mod config;
pub mod engine;
pub mod error;
pub mod event;
pub mod external_import;
pub mod image_meta;
pub mod local_cache;
pub mod model;
pub mod self_write_guard;
pub mod sidecar;
pub mod snippet;
pub mod sync_folder;
pub mod watcher;

pub use clip::{
    blake3_hex, delete_clip, format_utc_date_and_time, hash_prefix8, history_relative_path,
    is_supported_image_extension, is_supported_text_extension, load_clip_image, load_clip_text,
    parse_history_relative_path, parse_pinned_filename, parse_pinned_relative_path, pin_clip,
    pinned_relative_path, promote_history_clip, promote_history_clip_at, unpin_clip,
    write_image_history_clip, write_text_history_clip, ClipOrigin, ClipWriteOutcome, MovedClip,
    ParsedHistoryFilename, ParsedPinnedFilename, PromoteClipOutcome, PromoteSkipReason,
    SidecarOption, WriteClipOptions, WrittenClip, HASH_PREFIX_LEN,
};
pub use clip_scan::{
    inspect_clip_file, scan_clips, scan_zone_clips, ClipScanResult, ClipScanWarning,
    ClipWarningKind, ParsedClip, TimestampSource,
};
pub use config::{
    ConfigLoadResult, ConfigWarning, DisplayConfig, HistoryConfig, SyncConfig,
    CURRENT_CONFIG_SCHEMA,
};
pub use engine::{FoldclipEngine, ManagedExternalImportSession};
pub use error::FoldclipError;
pub use event::{emit_config_warnings, emit_zone_changes, CoreEvent, CoreEventListener};
pub use external_import::{
    import_external_batch, parse_clipy_snippets_xml, ExternalImportClip, ExternalImportClipPayload,
    ExternalImportExecution, ExternalImportReport, ExternalImportRequest, ExternalImportSession,
    ExternalImportSnippet, ExternalImportSnippetGroup,
};
pub use image_meta::{inspect_image, inspect_image_file, ImageFormat, ImageMetadata};
pub use local_cache::{
    is_local_file_clip_path, ClearHistoryReport, GcReport, HistoryOverview, LocalCache,
    ReconcileReport, ReconcileWarning, ReconcileWarningKind, SearchOptions, SearchResults,
    SearchScope, CURRENT_CACHE_SCHEMA, INDEX_DB_FILE_NAME, LARGE_TEXT_INDEX_THRESHOLD_BYTES,
    LOCAL_FILE_CLIP_PREFIX, MAX_LARGE_TEXT_INDEX_BYTES, THUMBNAILS_DIR_NAME,
    THUMBNAIL_MAX_DIMENSION,
};
pub use model::{
    ClipKind, ClipSummary, ClipZone, FoldGroup, SidecarMetadata, Snippet, SnippetGroup,
    SnippetSummary, SyncFolderStats,
};
pub use self_write_guard::{SelfWriteGuard, SELF_WRITE_TTL};
pub use sidecar::{is_sidecar_path, read_sidecar, sidecar_path_for, write_sidecar, SIDECAR_SUFFIX};
pub use snippet::{
    create_snippet, create_snippet_group, delete_snippet, delete_snippet_group,
    is_supported_snippet_extension, list_snippet_groups, list_snippets, move_snippet,
    move_snippet_group, parse_order_prefix, parse_snippet_content, read_folder_metadata,
    read_snippet, render_snippet_content, scan_snippets, update_snippet, update_snippet_group,
    write_folder_metadata, CreateSnippetGroupRequest, CreateSnippetRequest, OrderUpdate,
    ParsedSnippetContent, SnippetCatalog, SnippetFrontmatter, SnippetGroupMetadata,
    SnippetGroupMove, SnippetMove, SnippetMoveOutcome, SnippetRenderInput, SnippetScanWarning,
    SnippetWarningKind, UpdateSnippetGroupRequest, UpdateSnippetRequest,
    CURRENT_FOLDER_META_SCHEMA, DEFAULT_SORT_ORDER, FOLDER_META_FILE_NAME,
    PLACEHOLDER_SNIPPET_TITLE, UNCATEGORIZED_GROUP_ID, UNCATEGORIZED_GROUP_NAME,
};
pub use sync_folder::{
    atomic_write, default_sync_folder_path, is_syncthing_conflict, resolve_sync_folder_path,
    should_ignore_path, SyncFolder, DEFAULT_SYNC_FOLDER_GITIGNORE, SYNC_FOLDER_ENV_VAR,
};
pub use watcher::{
    FileWatcher, GC_ADDED_HISTORY_THRESHOLD, GC_INITIAL_DELAY, IDLE_RECONCILE_INTERVAL,
    WATCH_DEBOUNCE,
};
