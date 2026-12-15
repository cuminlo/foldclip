//! `Sync Folder` initialization, atomic writes, and relative-path ignore/conflict helpers.

use std::env;
use std::ffi::{OsStr, OsString};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use uuid::Uuid;

use crate::error::FoldclipError;

/// Default `.gitignore` template created when initializing a new `Sync Folder`.
pub const DEFAULT_SYNC_FOLDER_GITIGNORE: &str = "\
.foldclip-tmp-*
.DS_Store
._*
Thumbs.db
desktop.ini
.stfolder/
.syncthing.*.tmp
";

/// Subdirectory name for rolling `History Clip` files.
pub const HISTORY_DIR_NAME: &str = "history";
/// Subdirectory name for `Pinned Clip` files.
pub const PINNED_DIR_NAME: &str = "pinned";
/// Subdirectory name for `Snippet Group` directories and `Snippet` files.
pub const SNIPPETS_DIR_NAME: &str = "snippets";
/// Shared cross-device configuration filename at the `Sync Folder` root.
pub const CONFIG_FILE_NAME: &str = "config.toml";
/// Optional `.gitignore` filename at the `Sync Folder` root.
pub const GITIGNORE_FILE_NAME: &str = ".gitignore";
/// Environment variable overriding the default `Sync Folder` path in desktop and CLI clients.
pub const SYNC_FOLDER_ENV_VAR: &str = "FOLDCLIP_SYNC_FOLDER";

/// Returns the platform default `Sync Folder` path (`$HOME/.config/foldclip`).
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidPath`] if the user home directory cannot be determined.
pub fn default_sync_folder_path() -> Result<PathBuf, FoldclipError> {
    default_sync_folder_path_from(user_home_dir().as_deref())
}

/// Resolves the effective `Sync Folder` path in priority order:
///
/// 1. `explicit` path argument (when non-empty),
/// 2. `FOLDCLIP_SYNC_FOLDER` environment variable (when non-empty),
/// 3. Platform default from [`default_sync_folder_path`].
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidPath`] if no override is provided and the user home directory
/// cannot be determined.
pub fn resolve_sync_folder_path(explicit: Option<&Path>) -> Result<PathBuf, FoldclipError> {
    resolve_sync_folder_path_from(
        explicit,
        env::var_os(SYNC_FOLDER_ENV_VAR).as_deref(),
        user_home_dir().as_deref(),
    )
}

fn user_home_dir() -> Option<OsString> {
    env::var_os("HOME").filter(|value| !value.is_empty())
}

fn default_sync_folder_path_from(home: Option<&OsStr>) -> Result<PathBuf, FoldclipError> {
    let home = home.filter(|value| !value.is_empty()).ok_or_else(|| {
        FoldclipError::InvalidPath(
            "cannot resolve default sync folder: HOME environment variable is not set".to_owned(),
        )
    })?;
    Ok(PathBuf::from(home).join(".config").join("foldclip"))
}

fn resolve_sync_folder_path_from(
    explicit: Option<&Path>,
    env_override: Option<&OsStr>,
    home: Option<&OsStr>,
) -> Result<PathBuf, FoldclipError> {
    if let Some(path) = explicit.filter(|path| !path.as_os_str().is_empty()) {
        return Ok(path.to_path_buf());
    }
    if let Some(raw) = env_override.filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(raw));
    }
    default_sync_folder_path_from(home)
}

const TEMP_FILE_PREFIX: &str = ".foldclip-tmp-";
const SYNCTHING_CONFLICT_MARKER: &str = ".sync-conflict-";

/// Handle to the user-chosen `Sync Folder` root directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncFolder {
    root: PathBuf,
}

impl SyncFolder {
    /// Initializes a `Sync Folder` at `root` and ensures `history/`, `pinned/`, and `snippets/` exist.
    ///
    /// Creates `.gitignore` atomically with recommended ignore rules only when it does not yet exist.
    /// Does not create `config.toml` automatically, following the lazy config creation rule.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidPath`] or [`FoldclipError::Io`] if initialization fails.
    pub fn init(root: impl AsRef<Path>) -> Result<Self, FoldclipError> {
        let root_path = root.as_ref();
        if root_path.as_os_str().is_empty() {
            return Err(FoldclipError::InvalidPath(
                "sync folder path cannot be empty".to_owned(),
            ));
        }
        if root_path.exists() && !root_path.is_dir() {
            return Err(FoldclipError::InvalidPath(format!(
                "sync folder path is not a directory: {}",
                root_path.display()
            )));
        }

        fs::create_dir_all(root_path)?;
        let folder = Self {
            root: root_path.to_path_buf(),
        };

        for dir in [
            folder.history_dir(),
            folder.pinned_dir(),
            folder.snippets_dir(),
        ] {
            if dir.exists() && !dir.is_dir() {
                return Err(FoldclipError::InvalidPath(format!(
                    "expected directory but found file: {}",
                    dir.display()
                )));
            }
            fs::create_dir_all(dir)?;
        }

        let gitignore_path = folder.root.join(GITIGNORE_FILE_NAME);
        if !gitignore_path.exists() {
            atomic_write(&gitignore_path, DEFAULT_SYNC_FOLDER_GITIGNORE.as_bytes())?;
        }

        Ok(folder)
    }

    /// Opens an existing `Sync Folder` directory without creating missing files.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidPath`] if `root` is empty or not an existing directory.
    pub fn open(root: impl AsRef<Path>) -> Result<Self, FoldclipError> {
        let root_path = root.as_ref();
        if root_path.as_os_str().is_empty() {
            return Err(FoldclipError::InvalidPath(
                "sync folder path cannot be empty".to_owned(),
            ));
        }
        if !root_path.is_dir() {
            return Err(FoldclipError::InvalidPath(format!(
                "sync folder does not exist or is not a directory: {}",
                root_path.display()
            )));
        }
        Ok(Self {
            root: root_path.to_path_buf(),
        })
    }

    /// Returns the `Sync Folder` root path.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Returns `<root>/history`.
    pub fn history_dir(&self) -> PathBuf {
        self.root.join(HISTORY_DIR_NAME)
    }

    /// Returns `<root>/pinned`.
    pub fn pinned_dir(&self) -> PathBuf {
        self.root.join(PINNED_DIR_NAME)
    }

    /// Returns `<root>/snippets`.
    pub fn snippets_dir(&self) -> PathBuf {
        self.root.join(SNIPPETS_DIR_NAME)
    }

    /// Returns `<root>/config.toml`.
    pub fn config_path(&self) -> PathBuf {
        self.root.join(CONFIG_FILE_NAME)
    }
}

/// Atomically writes `bytes` to `target` using Write-Temp-Sync-Rename.
///
/// The temporary file is created in the same directory as `target` so `rename` stays atomic
/// on the underlying filesystem and is ignored by watchers via the `.foldclip-tmp-` prefix.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidPath`] or [`FoldclipError::Io`] if `target` is invalid or writing fails.
pub fn atomic_write(target: &Path, bytes: &[u8]) -> Result<(), FoldclipError> {
    let parent = target.parent().ok_or_else(|| {
        FoldclipError::InvalidPath(format!(
            "target path has no parent directory: {}",
            target.display()
        ))
    })?;
    if parent.as_os_str().is_empty() {
        return Err(FoldclipError::InvalidPath(format!(
            "target path has empty parent directory: {}",
            target.display()
        )));
    }
    if target.file_name().is_none() {
        return Err(FoldclipError::InvalidPath(format!(
            "target path has no filename: {}",
            target.display()
        )));
    }

    fs::create_dir_all(parent)?;

    let tmp_name = format!("{TEMP_FILE_PREFIX}{}", Uuid::new_v4());
    let tmp_path = parent.join(tmp_name);

    let write_result = (|| -> Result<(), FoldclipError> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp_path, target)?;
        Ok(())
    })();

    if write_result.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }

    write_result
}

/// Returns `true` if `path` must be ignored by Foldclip scanners and file watchers.
///
/// Ignores any path component starting with `.` (dot-files/dot-directories, `.foldclip-tmp-*`,
/// `.stfolder`, `.DS_Store`) as well as OS metadata artifacts (`Thumbs.db`, `desktop.ini`).
///
/// `path` must be relative to the Sync Folder root (e.g. `history/2026-01-01/x.txt`): every
/// component is inspected, so an absolute path under a dot-directory (`~/.config/...`) would be
/// misclassified as ignorable. All internal callers pass Sync Folder-relative paths.
pub fn should_ignore_path(path: &Path) -> bool {
    for component in path.components() {
        if let Component::Normal(segment) = component {
            let text = segment.to_string_lossy();
            if text.starts_with('.') {
                return true;
            }
            if text.eq_ignore_ascii_case("Thumbs.db") || text.eq_ignore_ascii_case("desktop.ini") {
                return true;
            }
        }
    }
    false
}

/// Returns `true` when `path` appears to be a Syncthing conflict file (`*.sync-conflict-*`).
pub fn is_syncthing_conflict(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.contains(SYNCTHING_CONFLICT_MARKER))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn init_creates_structure_and_gitignore_without_config() {
        let temp = TempDir::new().expect("create temp dir");
        let root = temp.path().join("foldclip-sync");

        let folder = SyncFolder::init(&root).expect("init sync folder");

        assert!(folder.history_dir().is_dir());
        assert!(folder.pinned_dir().is_dir());
        assert!(folder.snippets_dir().is_dir());
        assert!(!folder.config_path().exists());

        let gitignore = fs::read_to_string(root.join(GITIGNORE_FILE_NAME)).expect("read gitignore");
        assert!(gitignore.contains(".foldclip-tmp-*"));
        assert!(gitignore.contains(".stfolder/"));
    }

    #[test]
    fn init_preserves_existing_gitignore() {
        let temp = TempDir::new().expect("create temp dir");
        let root = temp.path();
        let custom_ignore = "# user custom rules\n*.bak\n";
        fs::write(root.join(GITIGNORE_FILE_NAME), custom_ignore).expect("write custom gitignore");

        SyncFolder::init(root).expect("init sync folder");

        let actual = fs::read_to_string(root.join(GITIGNORE_FILE_NAME)).expect("read gitignore");
        assert_eq!(actual, custom_ignore);
    }

    #[test]
    fn init_fails_when_root_is_regular_file() {
        let temp = TempDir::new().expect("create temp dir");
        let file_path = temp.path().join("not-a-dir");
        fs::write(&file_path, b"hello").expect("write regular file");

        let err = SyncFolder::init(&file_path).expect_err("expected invalid path error");
        assert!(matches!(err, FoldclipError::InvalidPath(_)));
    }

    #[test]
    fn atomic_write_creates_and_overwrites_without_temp_leftovers() {
        let temp = TempDir::new().expect("create temp dir");
        let target = temp.path().join("nested/sample.txt");

        atomic_write(&target, b"first payload").expect("first atomic write");
        assert_eq!(fs::read(&target).expect("read first"), b"first payload");

        atomic_write(&target, b"second payload").expect("second atomic write");
        assert_eq!(fs::read(&target).expect("read second"), b"second payload");

        let leftover_tmps: Vec<_> = fs::read_dir(target.parent().expect("parent"))
            .expect("read dir")
            .filter_map(|entry| entry.ok())
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(TEMP_FILE_PREFIX)
            })
            .collect();
        assert!(leftover_tmps.is_empty());
    }

    #[test]
    fn default_sync_folder_path_uses_home_config_foldclip() {
        let path = default_sync_folder_path_from(Some(OsStr::new("/Users/tester")))
            .expect("resolve default sync folder");
        assert_eq!(path, PathBuf::from("/Users/tester/.config/foldclip"));

        let err = default_sync_folder_path_from(None).expect_err("reject missing HOME");
        assert!(matches!(err, FoldclipError::InvalidPath(_)));
        let err_empty =
            default_sync_folder_path_from(Some(OsStr::new(""))).expect_err("reject empty HOME");
        assert!(matches!(err_empty, FoldclipError::InvalidPath(_)));
    }

    #[test]
    fn resolve_sync_folder_path_prefers_explicit_then_env_then_default() {
        let explicit = Path::new("/tmp/explicit-sync");
        let env_override = OsStr::new("/tmp/env-sync");
        let home = Some(OsStr::new("/Users/tester"));

        assert_eq!(
            resolve_sync_folder_path_from(Some(explicit), Some(env_override), home)
                .expect("explicit wins"),
            PathBuf::from("/tmp/explicit-sync")
        );
        assert_eq!(
            resolve_sync_folder_path_from(None, Some(env_override), home).expect("env wins"),
            PathBuf::from("/tmp/env-sync")
        );
        assert_eq!(
            resolve_sync_folder_path_from(Some(Path::new("")), Some(env_override), home)
                .expect("empty explicit falls back to env"),
            PathBuf::from("/tmp/env-sync")
        );
        assert_eq!(
            resolve_sync_folder_path_from(None, Some(OsStr::new("")), home)
                .expect("empty env falls back to default"),
            PathBuf::from("/Users/tester/.config/foldclip")
        );
        assert_eq!(
            resolve_sync_folder_path_from(None, None, home).expect("default fallback"),
            PathBuf::from("/Users/tester/.config/foldclip")
        );
        assert!(resolve_sync_folder_path_from(None, None, None).is_err());
    }

    #[test]
    fn ignore_and_conflict_path_rules() {
        assert!(should_ignore_path(Path::new(".DS_Store")));
        assert!(should_ignore_path(Path::new("history/.foldclip-tmp-123")));
        assert!(should_ignore_path(Path::new(".stfolder/marker")));
        assert!(should_ignore_path(Path::new(".git/HEAD")));
        assert!(should_ignore_path(Path::new("snippets/Thumbs.db")));
        assert!(should_ignore_path(Path::new("history/desktop.ini")));
        assert!(!should_ignore_path(Path::new(
            "history/2026-12-15/015301842_a1b2c3d4.txt"
        )));

        assert!(is_syncthing_conflict(Path::new(
            "snippets/01_work/note.sync-conflict-20261215-010203-ABCDEF.md"
        )));
        assert!(!is_syncthing_conflict(Path::new(
            "snippets/01_work/note.md"
        )));
    }
}
