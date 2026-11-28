//! Shared ids and types used across the minimal code crates.
//!
//! Kept deliberately small: anything with behaviour lives in its own crate.

use std::fmt;

/// Workspace-relative path with `/` separators (the form shown to the model).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PathKey(pub String);

impl fmt::Display for PathKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// 16-bit content tag of one file version, displayed as 4 uppercase hex digits (PLAN.md §8.3).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct Tag(pub u16);

impl fmt::Display for Tag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04X}", self.0)
    }
}

impl Tag {
    /// Parse 4 hex digits, case-insensitive.
    pub fn parse(s: &str) -> Option<Tag> {
        if s.len() != 4 {
            return None;
        }
        u16::from_str_radix(s, 16).ok().map(Tag)
    }
}

/// Internal monotonic id of a stored file version.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct VersionId(pub u32);

/// 1-based line number.
pub type LineNo = u32;

/// A `(path, tag, line)` coordinate the model points at.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Anchor {
    pub path: PathKey,
    pub tag: Tag,
    pub line: LineNo,
}

/// Closed taxonomy of edit/tool failures (PLAN.md Appendix C). Byte-stable names.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    MissingTag,
    UnknownTag,
    OtherFileTag,
    Stale,
    Unseen,
    OutOfRange,
    Overlap,
    Parse,
    NoChange,
    FileNotFound,
    Protected,
    Unread,
    WriteFailed,
    Loop,
    Exists,
    NoBlock,
    Register,
    Unsupported,
    Io,
    TooLarge,
    NoMatch,
    Ambiguous,
}

impl ErrorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorKind::MissingTag => "missing_tag",
            ErrorKind::UnknownTag => "unknown_tag",
            ErrorKind::OtherFileTag => "other_file_tag",
            ErrorKind::Stale => "stale",
            ErrorKind::Unseen => "unseen",
            ErrorKind::OutOfRange => "out_of_range",
            ErrorKind::Overlap => "overlap",
            ErrorKind::Parse => "parse",
            ErrorKind::NoChange => "no_change",
            ErrorKind::FileNotFound => "file_not_found",
            ErrorKind::Protected => "protected",
            ErrorKind::Unread => "unread",
            ErrorKind::WriteFailed => "write_failed",
            ErrorKind::Loop => "loop",
            ErrorKind::Exists => "exists",
            ErrorKind::NoBlock => "no_block",
            ErrorKind::Register => "register",
            ErrorKind::Unsupported => "unsupported",
            ErrorKind::Io => "io",
            ErrorKind::TooLarge => "too_large",
            ErrorKind::NoMatch => "no_match",
            ErrorKind::Ambiguous => "ambiguous",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_roundtrip() {
        let t = Tag(0x7c1e);
        assert_eq!(t.to_string(), "7C1E");
        assert_eq!(Tag::parse("7c1e"), Some(t));
        assert_eq!(Tag::parse("7C1"), None);
    }
}
