//! Background WebP thumbnail generation and cached thumbnail lifecycle helpers.
//!
//! Thumbnails live in `Local Cache` at `thumbnails/<hash>.webp` and are bounded to
//! [`THUMBNAIL_MAX_DIMENSION`] pixels on the longest edge while preserving aspect ratio.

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
use crate::sync_folder::atomic_write;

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
                            let _ = generate_thumbnail_file(&job.source_path, &job.dest_path);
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
    /// the image file or thumbnail cannot be read/written, or [`FoldclipError::InvalidImage`] if
    /// the image cannot be decoded, exceeds the decode memory limit, or cannot be encoded as WebP.
    pub fn generate_thumbnail(
        &self,
        source_path: &Path,
        hash: &str,
    ) -> Result<PathBuf, FoldclipError> {
        let dest_path = thumbnail_path_for_hash(&self.cache_dir, hash)?;
        generate_thumbnail_file(source_path, &dest_path)?;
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
    /// if the background worker is unavailable.
    pub fn enqueue_thumbnail(&self, source_path: &Path, hash: &str) -> Result<(), FoldclipError> {
        let dest_path = thumbnail_path_for_hash(&self.cache_dir, hash)?;
        self.thumbnails.enqueue(ThumbnailJob {
            source_path: source_path.to_path_buf(),
            dest_path,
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

fn generate_thumbnail_file(source_path: &Path, dest_path: &Path) -> Result<(), FoldclipError> {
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

fn map_image_error(err: image::ImageError) -> FoldclipError {
    match err {
        image::ImageError::IoError(io_err) => FoldclipError::Io(io_err),
        other => FoldclipError::InvalidImage(format!("image decode failed: {other}")),
    }
}
