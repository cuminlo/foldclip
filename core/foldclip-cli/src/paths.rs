//! Resolution of the `Sync Folder` and `Local Cache` directories.

use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use foldclip_core::{blake3_hex, resolve_sync_folder_path};

/// Environment variable overriding the default `Local Cache` directory.
const CACHE_DIR_ENV_VAR: &str = "FOLDCLIP_CACHE_DIR";

/// Resolves the effective `Sync Folder`: `--sync-folder` and the positional path must agree
/// when both are given, then [`resolve_sync_folder_path`] applies the env/default fallback chain.
pub(crate) fn resolve_sync_folder(
    flag: Option<&Path>,
    positional: Option<&Path>,
) -> Result<PathBuf, String> {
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
pub(crate) fn resolve_cache_dir(
    override_dir: Option<&Path>,
    sync_folder: &Path,
) -> Result<PathBuf, String> {
    let env_override = env::var_os(CACHE_DIR_ENV_VAR).filter(|value| !value.is_empty());
    cache_dir_from(override_dir, env_override.as_deref(), sync_folder)
}

pub(crate) fn cache_dir_from(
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

pub(crate) fn platform_cache_root() -> Option<PathBuf> {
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
