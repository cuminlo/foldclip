//! Reading, writing, and path helpers for optional `Sidecar` (`.meta.toml`) files.

use std::fs;
use std::path::{Path, PathBuf};

use crate::error::FoldclipError;
use crate::model::SidecarMetadata;
use crate::sync_folder::atomic_write;

/// Filename suffix for optional `Sidecar` metadata files paired with a `Clip`.
pub const SIDECAR_SUFFIX: &str = ".meta.toml";

/// Returns the clip stem when `file_name` is a sidecar filename (`<stem>.meta.toml`).
pub(crate) fn sidecar_stem(file_name: &str) -> Option<&str> {
    let suffix_start = file_name.len().checked_sub(SIDECAR_SUFFIX.len())?;
    if suffix_start == 0 {
        return None;
    }
    let (stem, suffix) = file_name.split_at(suffix_start);
    suffix.eq_ignore_ascii_case(SIDECAR_SUFFIX).then_some(stem)
}

/// Returns `true` when `path` ends with `.meta.toml` (ASCII case-insensitive).
pub fn is_sidecar_path(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| sidecar_stem(name).is_some())
}

/// Computes the `Sidecar` file path corresponding to `clip_path` (`<stem>.meta.toml`).
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidPath`] if `clip_path` has no non-empty parent directory, lacks
/// a valid UTF-8 file stem, or already points to a `Sidecar` file.
pub fn sidecar_path_for(clip_path: &Path) -> Result<PathBuf, FoldclipError> {
    if is_sidecar_path(clip_path) {
        return Err(FoldclipError::InvalidPath(format!(
            "cannot derive sidecar path for a sidecar file: {}",
            clip_path.display()
        )));
    }
    let parent = clip_path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or_else(|| {
            FoldclipError::InvalidPath(format!(
                "clip path has no parent directory: {}",
                clip_path.display()
            ))
        })?;
    let stem = clip_path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.is_empty())
        .ok_or_else(|| {
            FoldclipError::InvalidPath(format!(
                "clip path has no valid UTF-8 file stem: {}",
                clip_path.display()
            ))
        })?;

    Ok(parent.join(format!("{stem}{SIDECAR_SUFFIX}")))
}

/// Atomically serializes and writes `Sidecar` metadata paired with `clip_path`.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidPath`] when the sidecar path cannot be derived,
/// [`FoldclipError::SidecarSerialize`] if serialization fails, or [`FoldclipError::Io`] on disk
/// write errors.
pub fn write_sidecar(
    clip_path: &Path,
    metadata: &SidecarMetadata,
) -> Result<PathBuf, FoldclipError> {
    let sidecar_path = sidecar_path_for(clip_path)?;
    let rendered = toml::to_string_pretty(metadata).map_err(FoldclipError::SidecarSerialize)?;
    atomic_write(&sidecar_path, rendered.as_bytes())?;
    Ok(sidecar_path)
}

/// Reads and parses a `Sidecar` from disk.
///
/// # Errors
///
/// Returns [`FoldclipError::Io`] if reading fails or [`FoldclipError::SidecarParse`] if the TOML
/// payload is malformed.
pub fn read_sidecar(sidecar_path: &Path) -> Result<SidecarMetadata, FoldclipError> {
    let raw = fs::read_to_string(sidecar_path)?;
    toml::from_str(&raw).map_err(FoldclipError::SidecarParse)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn sidecar_path_detection_and_derivation() {
        assert!(is_sidecar_path(Path::new(
            "history/2026-12-15/015301842_a1b2c3d4.meta.toml"
        )));
        assert!(is_sidecar_path(Path::new("015301842_a1b2c3d4.META.TOML")));
        assert!(!is_sidecar_path(Path::new(".meta.toml")));
        assert!(!is_sidecar_path(Path::new("015301842_a1b2c3d4.txt")));

        let derived =
            sidecar_path_for(Path::new("/sync/history/2026-12-15/015301842_a1b2c3d4.txt"))
                .expect("derive sidecar path");
        assert_eq!(
            derived,
            PathBuf::from("/sync/history/2026-12-15/015301842_a1b2c3d4.meta.toml")
        );

        assert!(matches!(
            sidecar_path_for(Path::new("bare_filename.txt")),
            Err(FoldclipError::InvalidPath(_))
        ));
    }

    #[test]
    fn write_and_read_sidecar_roundtrip_and_optional_omission() {
        let temp = TempDir::new().expect("create temp dir");
        let clip_path = temp.path().join("015301842_a1b2c3d4.txt");
        fs::write(&clip_path, b"hello").expect("write clip placeholder");

        let meta = SidecarMetadata {
            schema: SidecarMetadata::CURRENT_SCHEMA,
            created_at_ms: 1_797_299_581_842,
            source_app: Some("com.microsoft.VSCode".to_owned()),
            source_app_name: None,
            device: Some("MacBook-Pro".to_owned()),
        };

        let sidecar_path = write_sidecar(&clip_path, &meta).expect("write sidecar");
        assert_eq!(
            sidecar_path,
            temp.path().join("015301842_a1b2c3d4.meta.toml")
        );

        let raw = fs::read_to_string(&sidecar_path).expect("read sidecar raw");
        assert!(!raw.contains("source_app_name"));

        let parsed = read_sidecar(&sidecar_path).expect("parse sidecar");
        assert_eq!(parsed, meta);
    }

    #[test]
    fn malformed_sidecar_returns_parse_error() {
        let temp = TempDir::new().expect("create temp dir");
        let bad_path = temp.path().join("broken.meta.toml");
        fs::write(&bad_path, "schema = \"not-an-integer\"").expect("write broken sidecar");

        let err = read_sidecar(&bad_path).expect_err("expected sidecar parse error");
        assert!(matches!(err, FoldclipError::SidecarParse(_)));
    }
}
