//! Percent-decoding, query-string parsing with repeated keys, and path utilities.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UrlError {
    TruncatedPercentEncoding,
    InvalidHexDigit,
    InvalidUtf8,
}

impl fmt::Display for UrlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UrlError::TruncatedPercentEncoding => write!(f, "truncated percent encoding"),
            UrlError::InvalidHexDigit => write!(f, "invalid hex digit in percent encoding"),
            UrlError::InvalidUtf8 => write!(f, "percent-decoded bytes are not valid UTF-8"),
        }
    }
}

impl std::error::Error for UrlError {}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn percent_decode(input: &str) -> Result<String, UrlError> {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err(UrlError::TruncatedPercentEncoding);
            }
            let hi = hex_val(bytes[i + 1]).ok_or(UrlError::InvalidHexDigit)?;
            let lo = hex_val(bytes[i + 2]).ok_or(UrlError::InvalidHexDigit)?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| UrlError::InvalidUtf8)
}

pub fn decode_query_component(input: &str) -> Result<String, UrlError> {
    let mut replaced = String::with_capacity(input.len());
    for ch in input.chars() {
        if ch == '+' {
            replaced.push(' ');
        } else {
            replaced.push(ch);
        }
    }
    percent_decode(&replaced)
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct QueryMap {
    entries: Vec<(String, String)>,
}

impl QueryMap {
    pub fn new() -> Self {
        QueryMap { entries: Vec::new() }
    }

    pub fn parse(raw: &str) -> Result<Self, UrlError> {
        let mut map = QueryMap::new();
        if raw.is_empty() {
            return Ok(map);
        }
        for part in raw.split('&') {
            if part.is_empty() {
                continue;
            }
            let (k, v) = match part.find('=') {
                Some(idx) => (&part[..idx], &part[idx + 1..]),
                None => (part, ""),
            };
            let key = decode_query_component(k)?;
            let value = decode_query_component(v)?;
            map.entries.push((key, value));
        }
        Ok(map)
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    pub fn get_all(&self, key: &str) -> Vec<&str> {
        self.entries.iter().filter(|(k, _)| k == key).map(|(_, v)| v.as_str()).collect()
    }

    pub fn entries(&self) -> &[(String, String)] {
        &self.entries
    }

    pub fn contains(&self, key: &str) -> bool {
        self.entries.iter().any(|(k, _)| k == key)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.entries.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }
}

pub fn split_path_and_query(target: &str) -> (&str, Option<&str>) {
    let without_fragment = match target.find('#') {
        Some(idx) => &target[..idx],
        None => target,
    };
    match without_fragment.find('?') {
        Some(idx) => (&without_fragment[..idx], Some(&without_fragment[idx + 1..])),
        None => (without_fragment, None),
    }
}

pub fn normalize_path(path: &str) -> String {
    let mut segments: Vec<&str> = Vec::new();
    for seg in path.split('/') {
        if !seg.is_empty() {
            segments.push(seg);
        }
    }
    if segments.is_empty() {
        return "/".to_string();
    }
    let mut out = String::new();
    for seg in segments {
        out.push('/');
        out.push_str(seg);
    }
    out
}

pub fn path_segments(path: &str) -> Result<Vec<String>, UrlError> {
    let normalized = normalize_path(path);
    if normalized == "/" {
        return Ok(Vec::new());
    }
    normalized
        .split('/')
        .filter(|s| !s.is_empty())
        .map(percent_decode)
        .collect()
}

pub fn encode_path_segment(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if is_unreserved(b) {
            out.push(b as char);
        } else {
            out.push('%');
            push_hex(b, &mut out);
        }
    }
    out
}

pub fn encode_query_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if is_unreserved(b) {
            out.push(b as char);
        } else if b == b' ' {
            out.push_str("%20");
        } else {
            out.push('%');
            push_hex(b, &mut out);
        }
    }
    out
}

fn is_unreserved(b: u8) -> bool {
    matches!(b, b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~')
}

fn push_hex(b: u8, out: &mut String) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    out.push(HEX[(b >> 4) as usize] as char);
    out.push(HEX[(b & 0x0f) as usize] as char);
}
