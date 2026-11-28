use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::time::SystemTime;

use mc_core::PathKey;
use xxhash_rust::xxh3::xxh3_64;

use crate::error::{FileEncoding, FsError};

/// Default maximum readable file size (4 MiB).
pub const DEFAULT_MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// Number of leading bytes scanned for NUL bytes during binary detection (8 KiB).
pub const BINARY_SNIFF_LEN: usize = 8 * 1024;

/// Detected line-ending style of a text file.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Eol {
    Lf,
    Crlf,
    Mixed,
    None,
}

/// Lightweight file metadata used for external-change detection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileMeta {
    pub mtime: Option<SystemTime>,
    pub size: u64,
    pub hash64: u64,
}

/// Result of reading an editable UTF-8 file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadResult {
    pub path: PathKey,
    /// Decoded UTF-8 text with any leading UTF-8 BOM stripped.
    pub text: String,
    /// File metadata computed from the raw on-disk bytes.
    pub meta: FileMeta,
    /// Whether a UTF-8 BOM (`EF BB BF`) was present.
    pub bom: bool,
    /// Detected line-ending style.
    pub eol: Eol,
    /// Whether the text ends with `\n`.
    pub final_newline: bool,
}

/// Read an existing regular file at `abs_path`, enforcing `max_bytes`, encoding rules,
/// and binary detection.
pub(crate) fn read_editable_file(abs_path: &Path, key: PathKey, max_bytes: u64) -> Result<ReadResult, FsError> {
    let os_meta = std::fs::metadata(abs_path).map_err(|source| FsError::Io {
        path: abs_path.to_path_buf(),
        source,
    })?;
    if !os_meta.file_type().is_file() {
        return Err(FsError::NotRegularFile {
            path: abs_path.to_path_buf(),
        });
    }
    let stated_size = os_meta.len();
    if stated_size > max_bytes {
        return Err(FsError::TooLarge {
            path: key,
            size: stated_size,
            max_bytes,
        });
    }

    let file = File::open(abs_path).map_err(|source| FsError::Io {
        path: abs_path.to_path_buf(),
        source,
    })?;

    let mut bytes = Vec::with_capacity((stated_size as usize).min(max_bytes as usize));
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|source| FsError::Io {
            path: abs_path.to_path_buf(),
            source,
        })?;

    if (bytes.len() as u64) > max_bytes {
        return Err(FsError::TooLarge {
            path: key,
            size: bytes.len() as u64,
            max_bytes,
        });
    }

    let meta = FileMeta {
        mtime: os_meta.modified().ok(),
        size: bytes.len() as u64,
        hash64: xxh3_64(&bytes),
    };

    decode_editable_bytes(&bytes, key, meta)
}

/// Decode raw file bytes as editable UTF-8 (with optional BOM), rejecting UTF-16/UTF-32 and binary data.
pub fn decode_editable_bytes(bytes: &[u8], path: PathKey, meta: FileMeta) -> Result<ReadResult, FsError> {
    // Check UTF-32 BOMs before UTF-16 LE because `FF FE 00 00` shares the `FF FE` prefix.
    if bytes.starts_with(&[0xFF, 0xFE, 0x00, 0x00]) {
        return Err(FsError::UnsupportedEncoding {
            path,
            encoding: FileEncoding::Utf32Le,
        });
    }
    if bytes.starts_with(&[0x00, 0x00, 0xFE, 0xFF]) {
        return Err(FsError::UnsupportedEncoding {
            path,
            encoding: FileEncoding::Utf32Be,
        });
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return Err(FsError::UnsupportedEncoding {
            path,
            encoding: FileEncoding::Utf16Le,
        });
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return Err(FsError::UnsupportedEncoding {
            path,
            encoding: FileEncoding::Utf16Be,
        });
    }

    let (bom, content) = if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        (true, rest)
    } else {
        if let Some(enc) = detect_bomless_utf16(bytes) {
            return Err(FsError::UnsupportedEncoding { path, encoding: enc });
        }
        (false, bytes)
    };

    let sniff_end = content.len().min(BINARY_SNIFF_LEN);
    if content[..sniff_end].contains(&0) {
        return Err(FsError::BinaryFile {
            path,
            reason: "NUL byte in first 8 KiB".to_owned(),
        });
    }

    let text = std::str::from_utf8(content).map_err(|e| FsError::BinaryFile {
        path: path.clone(),
        reason: format!("invalid UTF-8 at byte {}", e.valid_up_to()),
    })?;

    let eol = detect_eol(text);
    let final_newline = text.ends_with('\n');

    Ok(ReadResult {
        path,
        text: text.to_owned(),
        meta,
        bom,
        eol,
        final_newline,
    })
}

/// Convert UTF-16 bytes (BOM-tagged LE or BE) to UTF-8, if conversion is offered to the caller.
pub fn convert_utf16_to_utf8(bytes: &[u8]) -> Option<String> {
    let (le, payload) = if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        (true, rest)
    } else if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        (false, rest)
    } else {
        match detect_bomless_utf16(bytes)? {
            FileEncoding::Utf16Le => (true, bytes),
            FileEncoding::Utf16Be => (false, bytes),
            _ => return None,
        }
    };

    if payload.len() % 2 != 0 {
        return None;
    }

    let (chunks, _) = payload.as_chunks::<2>();
    let units = chunks.iter().map(|c| {
        if le {
            u16::from_le_bytes(*c)
        } else {
            u16::from_be_bytes(*c)
        }
    });

    char::decode_utf16(units).collect::<Result<String, _>>().ok()
}

fn detect_bomless_utf16(bytes: &[u8]) -> Option<FileEncoding> {
    let sniff = &bytes[..bytes.len().min(BINARY_SNIFF_LEN)];
    if sniff.len() < 4 || !sniff.len().is_multiple_of(2) {
        return None;
    }

    let pairs = sniff.len() / 2;
    let mut even_nul = 0usize;
    let mut odd_nul = 0usize;
    let (chunks, _) = sniff.as_chunks::<2>();
    for pair in chunks {
        if pair[0] == 0 {
            even_nul += 1;
        }
        if pair[1] == 0 {
            odd_nul += 1;
        }
    }

    if odd_nul > 0 && even_nul == 0 && odd_nul * 2 >= pairs && is_valid_utf16(sniff, true) {
        return Some(FileEncoding::Utf16Le);
    }
    if even_nul > 0 && odd_nul == 0 && even_nul * 2 >= pairs && is_valid_utf16(sniff, false) {
        return Some(FileEncoding::Utf16Be);
    }
    None
}

fn is_valid_utf16(bytes: &[u8], le: bool) -> bool {
    let (chunks, _) = bytes.as_chunks::<2>();
    let units = chunks.iter().map(|c| {
        if le {
            u16::from_le_bytes(*c)
        } else {
            u16::from_be_bytes(*c)
        }
    });
    char::decode_utf16(units).all(|r| r.is_ok())
}

fn detect_eol(text: &str) -> Eol {
    let mut crlf = 0usize;
    let mut lf = 0usize;
    let bytes = text.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'\n' {
            if i > 0 && bytes[i - 1] == b'\r' {
                crlf += 1;
            } else {
                lf += 1;
            }
        }
    }
    match (crlf, lf) {
        (0, 0) => Eol::None,
        (_, 0) => Eol::Crlf,
        (0, _) => Eol::Lf,
        _ => Eol::Mixed,
    }
}
