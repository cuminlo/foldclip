//! Background WebP thumbnail generation and cached thumbnail lifecycle helpers.
//!
//! Thumbnails live in `Local Cache` at `thumbnails/<hash>.webp` and are bounded to
//! [`THUMBNAIL_MAX_DIMENSION`] pixels on the longest edge while preserving aspect ratio.

use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};

use image::codecs::webp::WebPEncoder;
use image::{ExtendedColorType, ImageReader, Limits};

use super::schema::sqlite_err;
use super::LocalCache;
use crate::error::FoldclipError;
use crate::model::ClipKind;
use crate::sync_folder::{atomic_write, SyncFolder};
use crate::SyncConfig;

/// Subdirectory inside `Local Cache` that stores generated WebP thumbnails.
pub const THUMBNAILS_DIR_NAME: &str = "thumbnails";

/// Maximum width and height, in pixels, of a cached thumbnail's longest edge.
pub const THUMBNAIL_MAX_DIMENSION: u32 = 512;

const THUMBNAIL_FILE_EXTENSION: &str = "webp";
const MAX_HASH_LEN: usize = 128;
const MAX_THUMBNAIL_DECODE_ALLOC_BYTES: u64 = 64 * 1024 * 1024;

struct ThumbnailJob {
    source_path: PathBuf,
    dest_path: PathBuf,
    source_stamp: SourceStamp,
    max_source_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SourceStamp {
    byte_size: u64,
    mtime_sec: i64,
    mtime_nanos: i64,
}

impl SourceStamp {
    fn capture(path: &Path) -> Result<Self, FoldclipError> {
        let metadata = fs::symlink_metadata(path)?;
        let (mtime_sec, mtime_nanos) = match metadata.modified() {
            Ok(modified) => match modified.duration_since(std::time::UNIX_EPOCH) {
                Ok(duration) => (
                    i64::try_from(duration.as_secs()).unwrap_or(i64::MAX),
                    i64::from(duration.subsec_nanos()),
                ),
                Err(err) => {
                    let duration = err.duration();
                    (
                        -i64::try_from(duration.as_secs()).unwrap_or(i64::MAX),
                        i64::from(duration.subsec_nanos()),
                    )
                }
            },
            Err(_) => (0, 0),
        };
        Ok(Self {
            byte_size: metadata.len(),
            mtime_sec,
            mtime_nanos,
        })
    }

    fn matches(&self, path: &Path) -> bool {
        Self::capture(path).is_ok_and(|current| current == *self)
    }
}

enum ThumbnailMessage {
    Generate(ThumbnailJob),
    Flush(Sender<()>),
}

/// Background worker queue that serializes image decoding and WebP encoding off caller threads.
pub(crate) struct ThumbnailQueue {
    sender: Option<Sender<ThumbnailMessage>>,
    worker: Option<JoinHandle<()>>,
}

impl fmt::Debug for ThumbnailQueue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ThumbnailQueue").finish_non_exhaustive()
    }
}

impl ThumbnailQueue {
    /// Spawns the dedicated thumbnail worker thread.
    pub(super) fn start() -> Result<Self, FoldclipError> {
        let (sender, receiver) = mpsc::channel::<ThumbnailMessage>();
        let worker = thread::Builder::new()
            .name("foldclip-thumbnails".to_owned())
            .spawn(move || {
                while let Ok(message) = receiver.recv() {
                    match message {
                        ThumbnailMessage::Generate(job) => {
                            if job.dest_path.is_file() {
                                continue;
                            }
                            // Skip stale jobs whose source disappeared or changed after enqueue.
                            if !job.source_stamp.matches(&job.source_path) {
                                continue;
                            }
                            let _ = generate_thumbnail_file(
                                &job.source_path,
                                &job.dest_path,
                                job.max_source_bytes,
                            );
                        }
                        ThumbnailMessage::Flush(ack) => {
                            let _ = ack.send(());
                        }
                    }
                }
            })?;
        Ok(Self {
            sender: Some(sender),
            worker: Some(worker),
        })
    }

    fn enqueue(&self, job: ThumbnailJob) -> Result<(), FoldclipError> {
        let sender = self
            .sender
            .as_ref()
            .ok_or_else(|| FoldclipError::LocalCache("thumbnail queue is shut down".to_owned()))?;
        sender
            .send(ThumbnailMessage::Generate(job))
            .map_err(|_| FoldclipError::LocalCache("thumbnail worker stopped".to_owned()))
    }

    fn flush(&self) -> Result<(), FoldclipError> {
        let sender = self
            .sender
            .as_ref()
            .ok_or_else(|| FoldclipError::LocalCache("thumbnail queue is shut down".to_owned()))?;
        let (ack_tx, ack_rx) = mpsc::channel();
        sender
            .send(ThumbnailMessage::Flush(ack_tx))
            .map_err(|_| FoldclipError::LocalCache("thumbnail worker stopped".to_owned()))?;
        ack_rx
            .recv()
            .map_err(|_| FoldclipError::LocalCache("thumbnail worker stopped".to_owned()))
    }
}

impl Drop for ThumbnailQueue {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl LocalCache {
    /// Returns the absolute path of the cached WebP thumbnail for `hash`.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidInput`] if `hash` is empty, too long, or contains
    /// non-hexadecimal characters.
    pub fn thumbnail_path(&self, hash: &str) -> Result<PathBuf, FoldclipError> {
        thumbnail_path_for_hash(&self.cache_dir, hash)
    }

    /// Generates a WebP thumbnail synchronously from `source_path` and writes it into `Local Cache`
    /// under `hash`.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidInput`] if `hash` is invalid, [`FoldclipError::Io`] if
    /// the image file or thumbnail cannot be read/written, [`FoldclipError::PayloadTooLarge`] if
    /// the image exceeds `config.history.max_image_size_mb`, or [`FoldclipError::InvalidImage`] if
    /// the image cannot be decoded, exceeds the decode memory limit, or cannot be encoded as WebP.
    pub fn generate_thumbnail(
        &self,
        source_path: &Path,
        hash: &str,
        config: &SyncConfig,
    ) -> Result<PathBuf, FoldclipError> {
        let dest_path = thumbnail_path_for_hash(&self.cache_dir, hash)?;
        generate_thumbnail_file(source_path, &dest_path, max_source_bytes(config))?;
        Ok(dest_path)
    }

    /// Queues background WebP thumbnail generation for an image clip.
    ///
    /// The method returns immediately without decoding the image; the worker thread skips work
    /// when the destination thumbnail already exists and silently ignores decode failures.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::InvalidInput`] if `hash` is invalid or [`FoldclipError::LocalCache`]
    /// if the background worker is unavailable. A source that no longer exists is skipped.
    pub fn enqueue_thumbnail(
        &self,
        source_path: &Path,
        hash: &str,
        config: &SyncConfig,
    ) -> Result<(), FoldclipError> {
        let dest_path = thumbnail_path_for_hash(&self.cache_dir, hash)?;
        let source_stamp = match SourceStamp::capture(source_path) {
            Ok(stamp) => stamp,
            Err(FoldclipError::Io(err)) if err.kind() == ErrorKind::NotFound => return Ok(()),
            Err(err) => return Err(err),
        };
        self.thumbnails.enqueue(ThumbnailJob {
            source_path: source_path.to_path_buf(),
            dest_path,
            source_stamp,
            max_source_bytes: max_source_bytes(config),
        })
    }

    /// Blocks until all thumbnail generation jobs queued before this call have completed.
    ///
    /// # Errors
    ///
    /// Returns [`FoldclipError::LocalCache`] if the background thumbnail worker is unavailable.
    pub fn flush_thumbnails(&self) -> Result<(), FoldclipError> {
        self.thumbnails.flush()
    }

    /// Enqueues thumbnails for every indexed image clip whose cached thumbnail is missing and
    /// removes thumbnails no longer referenced by an image clip.
    pub(super) fn backfill_missing_thumbnails(
        &self,
        folder: &SyncFolder,
        config: &SyncConfig,
    ) -> Result<(), FoldclipError> {
        let rows = self.load_image_rows()?;
        let hashes: HashSet<String> = rows
            .iter()
            .filter(|(_, hash)| is_valid_thumbnail_hash(hash))
            .map(|(_, hash)| hash.clone())
            .collect();
        remove_orphan_thumbnail_files(&self.cache_dir, &hashes)?;

        for (relative_path, hash) in rows {
            if !is_valid_thumbnail_hash(&hash) {
                continue;
            }
            if thumbnail_path_if_valid(&self.cache_dir, &hash).is_some_and(|path| path.is_file()) {
                continue;
            }
            self.enqueue_thumbnail(&folder.root().join(relative_path), &hash, config)?;
        }
        Ok(())
    }

    /// Removes cached thumbnails whose hash is no longer referenced by an image clip.
    pub(super) fn sweep_orphan_thumbnails(&self) -> Result<usize, FoldclipError> {
        let hashes: HashSet<String> = self
            .load_image_rows()?
            .into_iter()
            .map(|(_, hash)| hash)
            .filter(|hash| is_valid_thumbnail_hash(hash))
            .collect();
        remove_orphan_thumbnail_files(&self.cache_dir, &hashes)
    }

    fn load_image_rows(&self) -> Result<Vec<(String, String)>, FoldclipError> {
        let mut stmt = self
            .conn
            .prepare("SELECT relative_path, hash FROM clips WHERE kind = 'image'")
            .map_err(sqlite_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(sqlite_err)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(sqlite_err)?);
        }
        Ok(out)
    }

    pub(super) fn remove_thumbnail_for_hash(&self, hash: &str) -> Result<bool, FoldclipError> {
        let Some(path) = thumbnail_path_if_valid(&self.cache_dir, hash) else {
            return Ok(false);
        };
        match fs::remove_file(path) {
            Ok(()) => Ok(true),
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
            Err(err) => Err(FoldclipError::Io(err)),
        }
    }

    pub(super) fn prune_thumbnail_if_unreferenced(
        &self,
        hash: &str,
    ) -> Result<bool, FoldclipError> {
        if self.has_image_clip_with_hash(hash)? {
            return Ok(false);
        }
        self.remove_thumbnail_for_hash(hash)
    }

    pub(super) fn has_image_clip_with_hash(&self, hash: &str) -> Result<bool, FoldclipError> {
        self.conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM clips WHERE kind = 'image' AND hash = ?1)",
                [hash],
                |row| row.get(0),
            )
            .map_err(sqlite_err)
    }
}

pub(super) fn thumbnail_relative_path(hash: &str) -> Option<String> {
    is_valid_thumbnail_hash(hash)
        .then(|| format!("{THUMBNAILS_DIR_NAME}/{hash}.{THUMBNAIL_FILE_EXTENSION}"))
}

fn thumbnail_path_for_hash(cache_dir: &Path, hash: &str) -> Result<PathBuf, FoldclipError> {
    if !is_valid_thumbnail_hash(hash) {
        return Err(FoldclipError::InvalidInput(format!(
            "invalid thumbnail hash: {hash:?}"
        )));
    }
    Ok(cache_dir
        .join(THUMBNAILS_DIR_NAME)
        .join(format!("{hash}.{THUMBNAIL_FILE_EXTENSION}")))
}

fn thumbnail_path_if_valid(cache_dir: &Path, hash: &str) -> Option<PathBuf> {
    is_valid_thumbnail_hash(hash).then(|| {
        cache_dir
            .join(THUMBNAILS_DIR_NAME)
            .join(format!("{hash}.{THUMBNAIL_FILE_EXTENSION}"))
    })
}

fn is_valid_thumbnail_hash(hash: &str) -> bool {
    !hash.is_empty()
        && hash.len() <= MAX_HASH_LEN
        && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn max_source_bytes(config: &SyncConfig) -> u64 {
    u64::from(config.history.max_image_size_mb).saturating_mul(1024 * 1024)
}

fn remove_orphan_thumbnail_files(
    cache_dir: &Path,
    referenced_hashes: &HashSet<String>,
) -> Result<usize, FoldclipError> {
    let dir = cache_dir.join(THUMBNAILS_DIR_NAME);
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(0),
        Err(err) => return Err(FoldclipError::Io(err)),
    };
    let mut removed = 0;
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some(THUMBNAIL_FILE_EXTENSION) {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        if !referenced_hashes.contains(stem) {
            fs::remove_file(path)?;
            removed += 1;
        }
    }
    Ok(removed)
}

fn generate_thumbnail_file(
    source_path: &Path,
    dest_path: &Path,
    max_source_bytes: u64,
) -> Result<(), FoldclipError> {
    let metadata = fs::symlink_metadata(source_path)?;
    if metadata.len() > max_source_bytes {
        return Err(FoldclipError::PayloadTooLarge {
            kind: ClipKind::Image,
            byte_size: metadata.len(),
            max_bytes: max_source_bytes,
        });
    }
    let mut reader = ImageReader::open(source_path).map_err(FoldclipError::Io)?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_THUMBNAIL_DECODE_ALLOC_BYTES);
    reader.limits(limits);
    let reader = reader.with_guessed_format().map_err(FoldclipError::Io)?;
    let (width, height, rgba) = {
        let image = reader.decode().map_err(map_image_error)?;
        let thumbnail = if image.width() > THUMBNAIL_MAX_DIMENSION
            || image.height() > THUMBNAIL_MAX_DIMENSION
        {
            image.thumbnail(THUMBNAIL_MAX_DIMENSION, THUMBNAIL_MAX_DIMENSION)
        } else {
            image
        };
        let rgba = thumbnail.to_rgba8();
        let (width, height) = rgba.dimensions();
        (width, height, rgba.into_raw())
    };

    let mut encoded = Vec::new();
    WebPEncoder::new_lossless(&mut encoded)
        .encode(&rgba, width, height, ExtendedColorType::Rgba8)
        .map_err(|err| {
            FoldclipError::InvalidImage(format!("WebP thumbnail encode failed: {err}"))
        })?;

    atomic_write(dest_path, &encoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_stamp_detects_content_size_changes() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("source.png");
        fs::write(&path, b"first").expect("write source");
        let stamp = SourceStamp::capture(&path).expect("capture stamp");

        fs::write(&path, b"second").expect("rewrite source");

        assert!(!stamp.matches(&path));
    }

    #[test]
    fn source_stamp_treats_missing_sources_as_stale() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("source.png");
        fs::write(&path, b"first").expect("write source");
        let stamp = SourceStamp::capture(&path).expect("capture stamp");

        fs::remove_file(&path).expect("remove source");

        assert!(!stamp.matches(&path));
    }
}

fn map_image_error(err: image::ImageError) -> FoldclipError {
    match err {
        image::ImageError::IoError(io_err) => FoldclipError::Io(io_err),
        other => FoldclipError::InvalidImage(format!("image decode failed: {other}")),
    }
}
