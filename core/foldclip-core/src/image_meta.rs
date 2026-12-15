//! Magic-header validation and dimension inspection for supported image payloads.

use crate::error::FoldclipError;

const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
const PNG_IHDR_LENGTH: u32 = 13;

// JPEG marker bytes used when scanning for Start-Of-Frame (SOF) dimensions.
const JPEG_MARKER_PREFIX: u8 = 0xFF;
const JPEG_MARKER_TEM: u8 = 0x01;
const JPEG_MARKER_RST_START: u8 = 0xD0;
const JPEG_MARKER_RST_END: u8 = 0xD8;
const JPEG_MARKER_SOS: u8 = 0xDA;
const JPEG_MARKER_EOI: u8 = 0xD9;
const JPEG_MARKER_SOF_START: u8 = 0xC0;
const JPEG_MARKER_SOF_END: u8 = 0xCF;
const JPEG_MARKER_DHT: u8 = 0xC4;
const JPEG_MARKER_JPG: u8 = 0xC8;
const JPEG_MARKER_DAC: u8 = 0xCC;

/// Supported image formats validated by magic header inspection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImageFormat {
    /// Portable Network Graphics (`.png`).
    Png,
    /// JPEG / JFIF image (`.jpg`).
    Jpeg,
    /// WebP image (`.webp`).
    Webp,
    /// Graphics Interchange Format (`.gif`).
    Gif,
}

impl ImageFormat {
    /// Returns the canonical lowercase file extension (without leading dot).
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
            Self::Gif => "gif",
        }
    }
}

/// Format and pixel dimensions extracted from an encoded image payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ImageMetadata {
    /// Detected image container format.
    pub format: ImageFormat,
    /// Image width in pixels (always `>= 1`).
    pub width: u32,
    /// Image height in pixels (always `>= 1`).
    pub height: u32,
}

/// Inspects an image byte slice by magic header and extracts its format and pixel dimensions.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidImage`] if `bytes` does not start with a recognized PNG, JPEG,
/// WebP, or GIF signature, is truncated before the dimension header, or reports a zero width or
/// height.
pub fn inspect_image(bytes: &[u8]) -> Result<ImageMetadata, FoldclipError> {
    if bytes.is_empty() {
        return Err(FoldclipError::InvalidImage(
            "image payload is empty".to_owned(),
        ));
    }

    let metadata = if bytes.starts_with(PNG_MAGIC) {
        parse_png(bytes)?
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        parse_gif(bytes)?
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        parse_webp(bytes)?
    } else if bytes.starts_with(&[0xFF, 0xD8]) {
        parse_jpeg(bytes)?
    } else {
        return Err(FoldclipError::InvalidImage(
            "unrecognized image magic header".to_owned(),
        ));
    };

    if metadata.width == 0 || metadata.height == 0 {
        return Err(FoldclipError::InvalidImage(format!(
            "image dimensions must be non-zero, got {}x{}",
            metadata.width, metadata.height
        )));
    }

    Ok(metadata)
}

fn parse_png(bytes: &[u8]) -> Result<ImageMetadata, FoldclipError> {
    let chunk_len = read_be_u32(bytes, 8)
        .ok_or_else(|| FoldclipError::InvalidImage("truncated PNG IHDR chunk".to_owned()))?;
    if bytes.get(12..16) != Some(b"IHDR") || chunk_len != PNG_IHDR_LENGTH {
        return Err(FoldclipError::InvalidImage(
            "PNG missing valid IHDR chunk".to_owned(),
        ));
    }
    let width = read_be_u32(bytes, 16)
        .ok_or_else(|| FoldclipError::InvalidImage("truncated PNG width".to_owned()))?;
    let height = read_be_u32(bytes, 20)
        .ok_or_else(|| FoldclipError::InvalidImage("truncated PNG height".to_owned()))?;

    Ok(ImageMetadata {
        format: ImageFormat::Png,
        width,
        height,
    })
}

fn parse_gif(bytes: &[u8]) -> Result<ImageMetadata, FoldclipError> {
    let width = read_le_u16(bytes, 6)
        .ok_or_else(|| FoldclipError::InvalidImage("truncated GIF header".to_owned()))?;
    let height = read_le_u16(bytes, 8)
        .ok_or_else(|| FoldclipError::InvalidImage("truncated GIF header".to_owned()))?;

    Ok(ImageMetadata {
        format: ImageFormat::Gif,
        width: u32::from(width),
        height: u32::from(height),
    })
}

fn parse_webp(bytes: &[u8]) -> Result<ImageMetadata, FoldclipError> {
    let chunk_tag = bytes
        .get(12..16)
        .ok_or_else(|| FoldclipError::InvalidImage("truncated WebP chunk header".to_owned()))?;

    match chunk_tag {
        b"VP8 " => {
            if bytes.get(23..26) != Some(&[0x9d, 0x01, 0x2a]) {
                return Err(FoldclipError::InvalidImage(
                    "invalid WebP VP8 frame start code".to_owned(),
                ));
            }
            let raw_width = read_le_u16(bytes, 26).ok_or_else(|| {
                FoldclipError::InvalidImage("truncated WebP VP8 width".to_owned())
            })?;
            let raw_height = read_le_u16(bytes, 28).ok_or_else(|| {
                FoldclipError::InvalidImage("truncated WebP VP8 height".to_owned())
            })?;
            Ok(ImageMetadata {
                format: ImageFormat::Webp,
                width: u32::from(raw_width & 0x3FFF),
                height: u32::from(raw_height & 0x3FFF),
            })
        }
        b"VP8L" => {
            if bytes.get(20) != Some(&0x2f) {
                return Err(FoldclipError::InvalidImage(
                    "invalid WebP VP8L signature byte".to_owned(),
                ));
            }
            let bits = read_le_u32(bytes, 21).ok_or_else(|| {
                FoldclipError::InvalidImage("truncated WebP VP8L dimensions".to_owned())
            })?;
            let width = (bits & 0x3FFF) + 1;
            let height = ((bits >> 14) & 0x3FFF) + 1;
            Ok(ImageMetadata {
                format: ImageFormat::Webp,
                width,
                height,
            })
        }
        b"VP8X" => {
            let chunk_size = read_le_u32(bytes, 16).ok_or_else(|| {
                FoldclipError::InvalidImage("truncated WebP VP8X chunk".to_owned())
            })?;
            if chunk_size < 10 {
                return Err(FoldclipError::InvalidImage(
                    "invalid WebP VP8X chunk size".to_owned(),
                ));
            }
            let width = read_le_u24(bytes, 24).ok_or_else(|| {
                FoldclipError::InvalidImage("truncated WebP VP8X width".to_owned())
            })? + 1;
            let height = read_le_u24(bytes, 27).ok_or_else(|| {
                FoldclipError::InvalidImage("truncated WebP VP8X height".to_owned())
            })? + 1;
            Ok(ImageMetadata {
                format: ImageFormat::Webp,
                width,
                height,
            })
        }
        _ => Err(FoldclipError::InvalidImage(
            "unsupported WebP chunk type".to_owned(),
        )),
    }
}

fn parse_jpeg(bytes: &[u8]) -> Result<ImageMetadata, FoldclipError> {
    let mut pos = 2usize;

    while pos < bytes.len() {
        if bytes.get(pos) != Some(&JPEG_MARKER_PREFIX) {
            return Err(FoldclipError::InvalidImage(
                "malformed JPEG marker stream".to_owned(),
            ));
        }

        while bytes.get(pos) == Some(&JPEG_MARKER_PREFIX) {
            pos += 1;
        }

        let marker = *bytes
            .get(pos)
            .ok_or_else(|| FoldclipError::InvalidImage("truncated JPEG marker".to_owned()))?;
        pos += 1;

        if marker == JPEG_MARKER_EOI || marker == JPEG_MARKER_SOS {
            break;
        }

        // Standalone markers without a segment length field.
        if marker == JPEG_MARKER_TEM
            || (JPEG_MARKER_RST_START..=JPEG_MARKER_RST_END).contains(&marker)
        {
            continue;
        }

        let seg_len = read_be_u16(bytes, pos)
            .map(usize::from)
            .ok_or_else(|| FoldclipError::InvalidImage("truncated JPEG segment".to_owned()))?;
        if seg_len < 2 {
            return Err(FoldclipError::InvalidImage(
                "invalid JPEG segment length".to_owned(),
            ));
        }

        let is_sof = (JPEG_MARKER_SOF_START..=JPEG_MARKER_SOF_END).contains(&marker)
            && !matches!(marker, JPEG_MARKER_DHT | JPEG_MARKER_JPG | JPEG_MARKER_DAC);
        if is_sof {
            if seg_len < 7 {
                return Err(FoldclipError::InvalidImage(
                    "invalid JPEG SOF segment length".to_owned(),
                ));
            }
            let height = read_be_u16(bytes, pos + 3).ok_or_else(|| {
                FoldclipError::InvalidImage("truncated JPEG SOF height".to_owned())
            })?;
            let width = read_be_u16(bytes, pos + 5).ok_or_else(|| {
                FoldclipError::InvalidImage("truncated JPEG SOF width".to_owned())
            })?;
            return Ok(ImageMetadata {
                format: ImageFormat::Jpeg,
                width: u32::from(width),
                height: u32::from(height),
            });
        }

        pos = pos
            .checked_add(seg_len)
            .filter(|&next| next <= bytes.len())
            .ok_or_else(|| FoldclipError::InvalidImage("truncated JPEG segment body".to_owned()))?;
    }

    Err(FoldclipError::InvalidImage(
        "JPEG missing Start-Of-Frame (SOF) header".to_owned(),
    ))
}

fn read_array<const N: usize>(bytes: &[u8], offset: usize) -> Option<[u8; N]> {
    let end = offset.checked_add(N)?;
    bytes.get(offset..end)?.try_into().ok()
}

fn read_be_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    read_array::<2>(bytes, offset).map(u16::from_be_bytes)
}

fn read_le_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    read_array::<2>(bytes, offset).map(u16::from_le_bytes)
}

fn read_le_u24(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = read_array::<3>(bytes, offset)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], 0]))
}

fn read_be_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    read_array::<4>(bytes, offset).map(u32::from_be_bytes)
}

fn read_le_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    read_array::<4>(bytes, offset).map(u32::from_le_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_png(width: u32, height: u32) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(PNG_MAGIC);
        out.extend_from_slice(&13u32.to_be_bytes());
        out.extend_from_slice(b"IHDR");
        out.extend_from_slice(&width.to_be_bytes());
        out.extend_from_slice(&height.to_be_bytes());
        out.extend_from_slice(&[8, 6, 0, 0, 0]); // bit depth, color type, compression, filter, interlace
        out.extend_from_slice(&[0, 0, 0, 0]); // dummy CRC
        out
    }

    fn sample_gif(width: u16, height: u16) -> Vec<u8> {
        let mut out = Vec::from(b"GIF89a".as_slice());
        out.extend_from_slice(&width.to_le_bytes());
        out.extend_from_slice(&height.to_le_bytes());
        out.extend_from_slice(&[0, 0, 0]);
        out
    }

    fn sample_jpeg(width: u16, height: u16) -> Vec<u8> {
        let mut out = vec![0xFF, 0xD8];
        // APP0 segment (length 6)
        out.extend_from_slice(&[0xFF, 0xE0, 0x00, 0x06, b'J', b'F', b'I', b'F']);
        // SOF0 segment (length 11)
        out.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x0B, 0x08]);
        out.extend_from_slice(&height.to_be_bytes());
        out.extend_from_slice(&width.to_be_bytes());
        out.extend_from_slice(&[0x03, 0x01, 0x11, 0x00]);
        out.extend_from_slice(&[0xFF, 0xD9]);
        out
    }

    fn sample_webp_vp8(width: u16, height: u16) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&22u32.to_le_bytes());
        out.extend_from_slice(b"WEBP");
        out.extend_from_slice(b"VP8 ");
        out.extend_from_slice(&10u32.to_le_bytes());
        out.extend_from_slice(&[0x10, 0x00, 0x00]); // frame tag
        out.extend_from_slice(&[0x9d, 0x01, 0x2a]); // start code
        out.extend_from_slice(&width.to_le_bytes());
        out.extend_from_slice(&height.to_le_bytes());
        out
    }

    fn sample_webp_vp8l(width: u32, height: u32) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&17u32.to_le_bytes());
        out.extend_from_slice(b"WEBP");
        out.extend_from_slice(b"VP8L");
        out.extend_from_slice(&5u32.to_le_bytes());
        out.push(0x2f);
        let packed = ((width - 1) & 0x3FFF) | (((height - 1) & 0x3FFF) << 14);
        out.extend_from_slice(&packed.to_le_bytes());
        out
    }

    fn sample_webp_vp8x(width: u32, height: u32) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&22u32.to_le_bytes());
        out.extend_from_slice(b"WEBP");
        out.extend_from_slice(b"VP8X");
        out.extend_from_slice(&10u32.to_le_bytes());
        out.extend_from_slice(&[0, 0, 0, 0]);
        let w = (width - 1).to_le_bytes();
        let h = (height - 1).to_le_bytes();
        out.extend_from_slice(&w[0..3]);
        out.extend_from_slice(&h[0..3]);
        out
    }

    #[test]
    fn inspects_png_jpeg_webp_and_gif_headers() {
        assert_eq!(
            inspect_image(&sample_png(640, 480)).expect("valid png"),
            ImageMetadata {
                format: ImageFormat::Png,
                width: 640,
                height: 480,
            }
        );
        assert_eq!(
            inspect_image(&sample_jpeg(1920, 1080)).expect("valid jpeg"),
            ImageMetadata {
                format: ImageFormat::Jpeg,
                width: 1920,
                height: 1080,
            }
        );
        assert_eq!(
            inspect_image(&sample_webp_vp8(640, 360)).expect("valid webp vp8"),
            ImageMetadata {
                format: ImageFormat::Webp,
                width: 640,
                height: 360,
            }
        );
        assert_eq!(
            inspect_image(&sample_webp_vp8l(320, 240)).expect("valid webp vp8l"),
            ImageMetadata {
                format: ImageFormat::Webp,
                width: 320,
                height: 240,
            }
        );
        assert_eq!(
            inspect_image(&sample_webp_vp8x(800, 600)).expect("valid webp vp8x"),
            ImageMetadata {
                format: ImageFormat::Webp,
                width: 800,
                height: 600,
            }
        );
        assert_eq!(
            inspect_image(&sample_gif(128, 64)).expect("valid gif"),
            ImageMetadata {
                format: ImageFormat::Gif,
                width: 128,
                height: 64,
            }
        );
    }

    #[test]
    fn rejects_empty_forged_truncated_and_zero_dimension_images() {
        assert!(matches!(
            inspect_image(&[]),
            Err(FoldclipError::InvalidImage(_))
        ));
        assert!(matches!(
            inspect_image(b"not an image"),
            Err(FoldclipError::InvalidImage(_))
        ));
        assert!(matches!(
            inspect_image(&sample_png(100, 100)[..16]),
            Err(FoldclipError::InvalidImage(_))
        ));
        assert!(matches!(
            inspect_image(&sample_png(0, 100)),
            Err(FoldclipError::InvalidImage(_))
        ));
        assert!(matches!(
            inspect_image(&sample_gif(10, 0)),
            Err(FoldclipError::InvalidImage(_))
        ));
    }
}
