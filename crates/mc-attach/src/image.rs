//! Magic-byte image identification and bounded header parsing.
//!
//! The file extension is never consulted: the bytes decide the media type. Only the few bytes needed for the
//! dimensions are read, so a truncated or hostile header returns a typed error instead of a panic.

use crate::error::AttachmentError;

/// Identified image format: MIME type plus pixel dimensions from the header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageInfo {
    pub media_type: &'static str,
    /// Short name used in malformed-header errors.
    pub format: &'static str,
    pub width: u32,
    pub height: u32,
}

const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
const JPEG_MAGIC: [u8; 3] = [0xff, 0xd8, 0xff];
const GIF_MAGIC: [u8; 6] = *b"GIF87a";
const GIF_MAGIC_89: [u8; 6] = *b"GIF89a";
const WEBP_MAGIC: [u8; 4] = *b"WEBP";

/// Sniff `bytes` and return the media type and dimensions, or a typed error.
pub(crate) fn sniff(label: &str, bytes: &[u8]) -> Result<ImageInfo, AttachmentError> {
    let malformed = |format: &'static str, reason: &'static str| AttachmentError::MalformedImage {
        label: label.to_owned(),
        format,
        reason,
    };

    if bytes.starts_with(&PNG_MAGIC) {
        if bytes.len() < 24 || &bytes[12..16] != b"IHDR" {
            return Err(malformed("PNG", "missing IHDR chunk"));
        }
        let width = be32(&bytes[16..20]);
        let height = be32(&bytes[20..24]);
        if width == 0 || height == 0 {
            return Err(malformed("PNG", "zero dimension"));
        }
        return Ok(ImageInfo {
            media_type: "image/png",
            format: "PNG",
            width,
            height,
        });
    }

    if bytes.starts_with(&JPEG_MAGIC) {
        let Some((width, height)) = jpeg_dimensions(bytes) else {
            return Err(malformed("JPEG", "no SOF marker before compressed data"));
        };
        return Ok(ImageInfo {
            media_type: "image/jpeg",
            format: "JPEG",
            width,
            height,
        });
    }

    if bytes.starts_with(&GIF_MAGIC) || bytes.starts_with(&GIF_MAGIC_89) {
        if bytes.len() < 10 {
            return Err(malformed("GIF", "truncated logical screen descriptor"));
        }
        let width = u16::from_le_bytes([bytes[6], bytes[7]]) as u32;
        let height = u16::from_le_bytes([bytes[8], bytes[9]]) as u32;
        if width == 0 || height == 0 {
            return Err(malformed("GIF", "zero dimension"));
        }
        return Ok(ImageInfo {
            media_type: "image/gif",
            format: "GIF",
            width,
            height,
        });
    }

    if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == WEBP_MAGIC {
        if bytes.len() < 20 {
            return Err(malformed("WebP", "truncated chunk header"));
        }
        let chunk = &bytes[12..16];
        let payload = &bytes[20..];
        let (width, height) = if chunk == b"VP8X" {
            if payload.len() < 10 {
                return Err(malformed("WebP", "truncated VP8X canvas"));
            }
            let width = le24(&payload[4..7]) + 1;
            let height = le24(&payload[7..10]) + 1;
            (width, height)
        } else if chunk == b"VP8 " {
            if payload.len() < 10 || payload[3..6] != [0x9d, 0x01, 0x2a] {
                return Err(malformed("WebP", "invalid VP8 frame header"));
            }
            let width = u16::from_le_bytes([payload[6], payload[7]]) as u32 & 0x3fff;
            let height = u16::from_le_bytes([payload[8], payload[9]]) as u32 & 0x3fff;
            (width, height)
        } else if chunk == b"VP8L" {
            if payload.len() < 5 || payload[0] != 0x2f {
                return Err(malformed("WebP", "invalid VP8L signature"));
            }
            let b1 = payload[1] as u32;
            let b2 = payload[2] as u32;
            let b3 = payload[3] as u32;
            let b4 = payload[4] as u32;
            let width = 1 + (b1 | ((b2 & 0x3f) << 8));
            let height = 1 + ((b2 >> 6) | (b3 << 2) | ((b4 & 0x0f) << 10));
            (width, height)
        } else {
            return Err(malformed("WebP", "unknown chunk (expected VP8X, VP8 or VP8L)"));
        };
        if width == 0 || height == 0 {
            return Err(malformed("WebP", "zero dimension"));
        }
        return Ok(ImageInfo {
            media_type: "image/webp",
            format: "WebP",
            width,
            height,
        });
    }

    Err(AttachmentError::UnsupportedImageFormat {
        label: label.to_owned(),
    })
}

fn be32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

fn le24(bytes: &[u8]) -> u32 {
    (bytes[0] as u32) | ((bytes[1] as u32) << 8) | ((bytes[2] as u32) << 16)
}

/// Walk JPEG marker segments until a Start-of-Frame marker gives the dimensions. Standalone markers (including
/// the entropy-coded data marker `SOS`) terminate the scan without a result.
fn jpeg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut i = 2usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i] == 0xff {
            i += 1;
        }
        if i >= bytes.len() {
            return None;
        }
        let marker = bytes[i];
        i += 1;
        // TEM and RST markers have no length field; SOS begins the compressed data.
        if marker == 0x01 || (0xd0..=0xd7).contains(&marker) {
            continue;
        }
        if marker == 0xd8 || marker == 0xd9 || marker == 0xda {
            return None;
        }
        if i + 2 > bytes.len() {
            return None;
        }
        let segment_len = u16::from_be_bytes([bytes[i], bytes[i + 1]]) as usize;
        if segment_len < 2 || i + segment_len > bytes.len() {
            return None;
        }
        let is_sof = matches!(
            marker,
            0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf
        );
        if is_sof {
            if segment_len < 7 {
                return None;
            }
            let height = u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]) as u32;
            let width = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]) as u32;
            if width == 0 || height == 0 {
                return None;
            }
            return Some((width, height));
        }
        i += segment_len;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut v = PNG_MAGIC.to_vec();
        v.extend_from_slice(&13u32.to_be_bytes());
        v.extend_from_slice(b"IHDR");
        v.extend_from_slice(&width.to_be_bytes());
        v.extend_from_slice(&height.to_be_bytes());
        v
    }

    #[test]
    fn sniffs_png_dimensions_from_header() {
        let info = sniff("a.png", &png(1200, 800)).unwrap();
        assert_eq!(info.media_type, "image/png");
        assert_eq!((info.width, info.height), (1200, 800));
    }

    #[test]
    fn sniffs_gif_dimensions_little_endian() {
        let mut bytes = b"GIF89a".to_vec();
        bytes.extend_from_slice(&320u16.to_le_bytes());
        bytes.extend_from_slice(&240u16.to_le_bytes());
        let info = sniff("a.gif", &bytes).unwrap();
        assert_eq!(info.media_type, "image/gif");
        assert_eq!((info.width, info.height), (320, 240));
    }

    #[test]
    fn sniffs_jpeg_dimensions_after_fill_bytes() {
        let mut bytes = vec![0xff, 0xd8, 0xff, 0xff, 0xe0, 0x00, 0x04, 0xaa, 0xbb];
        bytes.extend_from_slice(&[0xff, 0xc0, 0x00, 0x07, 0x08]);
        bytes.extend_from_slice(&48u16.to_be_bytes());
        bytes.extend_from_slice(&64u16.to_be_bytes());
        let info = sniff("a.jpg", &bytes).unwrap();
        assert_eq!(info.media_type, "image/jpeg");
        assert_eq!((info.width, info.height), (64, 48));
    }

    #[test]
    fn sniffs_all_three_webp_variants() {
        let mut extended = b"RIFF".to_vec();
        extended.extend_from_slice(&20u32.to_le_bytes());
        extended.extend_from_slice(b"WEBPVP8X");
        extended.extend_from_slice(&10u32.to_le_bytes());
        extended.extend_from_slice(&[0, 0, 0, 0]);
        extended.extend_from_slice(&(1455u32).to_le_bytes()[..3]);
        extended.extend_from_slice(&(1091u32).to_le_bytes()[..3]);
        let info = sniff("a.webp", &extended).unwrap();
        assert_eq!(info.media_type, "image/webp");
        assert_eq!((info.width, info.height), (1456, 1092));

        let mut lossy = b"RIFF".to_vec();
        lossy.extend_from_slice(&20u32.to_le_bytes());
        lossy.extend_from_slice(b"WEBPVP8 ");
        lossy.extend_from_slice(&10u32.to_le_bytes());
        lossy.extend_from_slice(&[0, 0, 0, 0x9d, 0x01, 0x2a]);
        lossy.extend_from_slice(&11u16.to_le_bytes());
        lossy.extend_from_slice(&22u16.to_le_bytes());
        let info = sniff("b.webp", &lossy).unwrap();
        assert_eq!((info.width, info.height), (11, 22));

        let mut lossless = b"RIFF".to_vec();
        lossless.extend_from_slice(&20u32.to_le_bytes());
        lossless.extend_from_slice(b"WEBPVP8L");
        lossless.extend_from_slice(&10u32.to_le_bytes());
        lossless.extend_from_slice(&[0x2f, 0x39, 0x01, 0x01, 0x00]);
        let info = sniff("c.webp", &lossless).unwrap();
        assert_eq!((info.width, info.height), (314, 5));
    }

    #[test]
    fn extension_is_ignored_and_truncated_headers_are_typed_errors() {
        let text = b"not an image, despite the .png name".to_vec();
        assert!(matches!(
            sniff("looks-like-a.png", &text),
            Err(AttachmentError::UnsupportedImageFormat { label }) if label == "looks-like-a.png"
        ));
        assert!(matches!(
            sniff("short.png", &PNG_MAGIC),
            Err(AttachmentError::MalformedImage { format: "PNG", .. })
        ));
        assert!(matches!(
            sniff("short.gif", b"GIF89a"),
            Err(AttachmentError::MalformedImage { format: "GIF", .. })
        ));
        assert!(matches!(
            sniff("short.webp", b"RIFF\x14\x00\x00\x00WEBP"),
            Err(AttachmentError::MalformedImage { format: "WebP", .. })
        ));
    }
}
