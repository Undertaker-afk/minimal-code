//! Classification of single patch lines: rows, op lines (with §7.3.4 lenient spellings), headers, envelope.

use mc_core::{LineNo, Tag};

use crate::ast::{Loc, OpHeader, Reg, TagRef};

/// What one line (CR already stripped) is, independent of parser state.
#[derive(Debug)]
pub(crate) enum Class<'a> {
    /// Empty or whitespace only.
    Blank,
    /// `+text`.
    Row(&'a str),
    /// Trimmed line starts with ```` ``` ````; `bare` when it is exactly ```` ``` ````.
    Fence {
        bare: bool,
    },
    Begin,
    End,
    /// Trimmed `[...]`.
    Header(&'a str),
    Op(OpLine),
    /// Anything else (a body row without `+`, garbage, …).
    Bare(&'a str),
}

/// A parsed op line.
#[derive(Clone, Debug)]
pub(crate) enum OpLine {
    /// Recognised as an op (keyword or missing-`PUT` range) but malformed.
    Invalid,
    /// `PUT loc:`; rows follow.
    Body(Loc),
    /// A complete op without body (`CUT`, paste with `@reg`, `REM`, `MV`).
    Done(OpHeader),
    /// `PUT loc` without colon or register: a paste of the anonymous register, or (if rows follow) a `PUT loc:`
    /// with a forgotten colon. Resolved by the next line.
    Pending(Loc),
}

/// Kinds of a bare (un-prefixed) line inside a body.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum BareKind<'a> {
    /// `-x` or ` x`.
    Diff,
    /// `120:foo`; carries the number.
    ReadRow(&'a str),
    /// `…`.
    Elision,
    /// Safe to auto-prefix.
    Text,
}

pub(crate) fn classify(text: &str) -> Class<'_> {
    if text.trim().is_empty() {
        return Class::Blank;
    }
    if let Some(row) = text.strip_prefix('+') {
        return Class::Row(row);
    }
    let t = text.trim();
    if t.starts_with("```") {
        return Class::Fence { bare: t == "```" };
    }
    match t {
        "*** Begin Patch" => return Class::Begin,
        "*** End Patch" => return Class::End,
        _ => {}
    }
    if t.len() >= 2 && t.starts_with('[') && t.ends_with(']') {
        return Class::Header(t);
    }
    let indented = text.len() != text.trim_start().len();
    match parse_op(t) {
        None => Class::Bare(text),
        // An indented line that only looks like an op keyword is most likely code.
        Some(OpLine::Invalid) if indented => Class::Bare(text),
        Some(op) => Class::Op(op),
    }
}

pub(crate) fn bare_kind(text: &str) -> BareKind<'_> {
    if text.starts_with('-') || text.starts_with(' ') {
        return BareKind::Diff;
    }
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 && text.as_bytes().get(digits) == Some(&b':') {
        return BareKind::ReadRow(&text[..digits]);
    }
    if text.trim() == "…" {
        return BareKind::Elision;
    }
    BareKind::Text
}

/// `Some` when the trimmed line is an op attempt.
fn parse_op(t: &str) -> Option<OpLine> {
    if t == "REM" {
        return Some(OpLine::Done(OpHeader::Rem));
    }
    if let Some(rest) = t.strip_prefix("MV") {
        if rest.is_empty() {
            return Some(OpLine::Invalid);
        }
        if !rest.starts_with(char::is_whitespace) {
            return None;
        }
        let dest = strip_dot_slash(rest.trim());
        if dest.is_empty() {
            return Some(OpLine::Invalid);
        }
        return Some(OpLine::Done(OpHeader::Mv { dest: dest.to_string() }));
    }
    for (kw, is_put) in [("PUT", true), ("CUT", false)] {
        if let Some(rest) = t.strip_prefix(kw) {
            if rest.starts_with(|c: char| c.is_alphanumeric() || c == '_') {
                return None;
            }
            return Some(parse_put_cut(is_put, rest).unwrap_or(OpLine::Invalid));
        }
    }
    // `N.=M:` without PUT.
    let range = t.strip_suffix(':')?;
    let (a, b) = range.split_once(".=")?;
    if !is_digits(a) || !is_digits(b) {
        return None;
    }
    Some(range_loc(num(a), num(b)).map_or(OpLine::Invalid, OpLine::Body))
}

fn parse_put_cut(is_put: bool, rest: &str) -> Option<OpLine> {
    let mut s = rest.trim();
    let colon = match s.strip_suffix(':') {
        Some(x) => {
            s = x.trim_end();
            true
        }
        None => false,
    };
    let mut reg = None;
    if let Some((left, name)) = s.split_once('@') {
        let name = name.trim();
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            return None;
        }
        reg = Some(Reg::Named(name.to_string()));
        s = left.trim_end();
    }
    let loc = parse_loc(s)?;
    if !is_put {
        return match loc {
            Loc::Range(..) | Loc::Block(_) => Some(OpLine::Done(OpHeader::Cut { loc, reg })),
            _ => None,
        };
    }
    match (colon, reg) {
        (true, Some(_)) => None,
        (true, None) => Some(OpLine::Body(loc)),
        (false, Some(_)) if matches!(loc, Loc::AfterBlock(_)) => None,
        (false, Some(reg)) => Some(OpLine::Done(OpHeader::Paste { loc, reg })),
        (false, None) => Some(OpLine::Pending(loc)),
    }
}

fn parse_loc(s: &str) -> Option<Loc> {
    if let Some(r) = s.strip_prefix('<') {
        return line_no(r).map(Loc::Before);
    }
    if let Some(r) = s.strip_prefix('>') {
        let r = r.trim();
        if r == "$" {
            return Some(Loc::Eof);
        }
        if let Some(n) = r.strip_suffix('*') {
            return line_no(n).map(Loc::AfterBlock);
        }
        return line_no(r).map(Loc::After);
    }
    if let Some(n) = s.strip_suffix('*') {
        return line_no(n).map(Loc::Block);
    }
    // Canonical `.=` first; then the lenient spellings `:=`, `..`, `-`, `–`, `.` and a single number.
    for sep in [".=", ":=", "..", "-", "–", "."] {
        if let Some((a, b)) = s.split_once(sep) {
            return range_loc(line_no(a)?, line_no(b)?);
        }
    }
    line_no(s).map(|n| Loc::Range(n, n))
}

fn range_loc(a: LineNo, b: LineNo) -> Option<Loc> {
    (a >= 1 && a <= b).then_some(Loc::Range(a, b))
}

/// A 1-based line number (surrounding spaces tolerated, normalised away).
fn line_no(s: &str) -> Option<LineNo> {
    let s = s.trim();
    if !is_digits(s) {
        return None;
    }
    s.parse::<LineNo>().ok().filter(|&n| n >= 1)
}

fn is_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// Only for strings already checked by [`is_digits`]; overflow maps to 0, which every caller rejects.
fn num(s: &str) -> LineNo {
    s.parse().unwrap_or(0)
}

fn strip_dot_slash(mut p: &str) -> &str {
    while let Some(rest) = p.strip_prefix("./") {
        p = rest;
    }
    p
}

/// Parsed `[PATH#TAG]` header.
pub(crate) struct Header {
    pub path: String,
    pub tag: TagRef,
    pub canonical: String,
}

/// `t` is the trimmed `[...]` line. `None` when no path remains.
pub(crate) fn parse_header(t: &str) -> Option<Header> {
    let mut inner = t[1..t.len() - 1].trim();
    if let Some(rest) = inner.strip_prefix("*** Update File:") {
        inner = rest.trim();
    }
    let (path, tag) = match inner.rfind('#') {
        Some(i) => (inner[..i].trim(), Some(inner[i + 1..].trim())),
        None => (inner, None),
    };
    let path = strip_dot_slash(path);
    if path.is_empty() {
        return None;
    }
    let tag = match tag {
        None | Some("") => TagRef::Missing,
        Some(s) if s.eq_ignore_ascii_case("NEW") => TagRef::New,
        Some(s) if s.len() == 4 && s.bytes().all(|b| b.is_ascii_hexdigit()) => {
            TagRef::Hex(Tag(u16::from_str_radix(s, 16).ok()?))
        }
        Some(s) => TagRef::Placeholder(s.to_string()),
    };
    let canonical = format!("[{path}{tag}]");
    Some(Header {
        path: path.to_string(),
        tag,
        canonical,
    })
}
