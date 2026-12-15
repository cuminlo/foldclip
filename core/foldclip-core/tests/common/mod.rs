#![allow(dead_code)]

use std::path::{Component, Path};

pub fn sample_png_bytes(width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    out.extend_from_slice(&13u32.to_be_bytes());
    out.extend_from_slice(b"IHDR");
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(&height.to_be_bytes());
    out.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    out
}

pub fn to_posix_path(rel_path: &Path) -> String {
    let mut segments = Vec::new();
    for component in rel_path.components() {
        if let Component::Normal(segment) = component {
            segments.push(segment.to_string_lossy().into_owned());
        }
    }
    segments.join("/")
}
