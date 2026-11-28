//! Op-line and header recognition, including §7.3.4 lenient spellings.

use mc_core::Tag;

use crate::ast::{OpHeader, Range, Reg};
use crate::messages;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OpParse {
    Ok {
        header: OpHeader,
        canonical: String,
    },
    /// Recognized as an op but malformed in a way the parser should reject.
    Malformed {
        message: String,
    },
    /// Not an op line.
    NotOp,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum HeaderParse {
    Ok {
        path: String,
        tag: Option<Tag>,
        canonical: String,
    },
    Malformed {
        message: String,
    },
    NotHeader,
}

pub(crate) fn parse_header(line: &str) -> HeaderParse {
    let trimmed = line.trim();
    if !trimmed.starts_with('[') || !trimmed.ends_with(']') {
        return HeaderParse::NotHeader;
    }
    let inner = &trimmed[1..trimmed.len() - 1];
    let inner = inner
        .strip_prefix("*** Update File:")
        .or_else(|| inner.strip_prefix("*** Add File:"))
        .or_else(|| inner.strip_prefix("*** Delete File:"))
        .map(str::trim)
        .unwrap_or(inner);
    if inner.is_empty() {
        return HeaderParse::Malformed {
            message: messages::BAD_HEADER.to_string(),
        };
    }
    let (path, tag) = if let Some(hash) = inner.rfind('#') {
        let (p, t) = inner.split_at(hash);
        let tag_str = t[1..].trim();
        if p.is_empty() {
            return HeaderParse::Malformed {
                message: messages::BAD_HEADER.to_string(),
            };
        }
        match parse_tag_token(tag_str) {
            Some(tag) => (p.trim().to_string(), Some(tag)),
            None => {
                return HeaderParse::Malformed {
                    message: format!("malformed tag '#{tag_str}'; expected # followed by 4 hex chars"),
                };
            }
        }
    } else {
        (inner.trim().to_string(), None)
    };
    if path.is_empty() || path.contains('\n') || path.contains('\r') {
        return HeaderParse::Malformed {
            message: messages::BAD_HEADER.to_string(),
        };
    }
    let canonical = match tag {
        Some(t) => format!("[{}#{}]", path, t),
        None => format!("[{}]", path),
    };
    HeaderParse::Ok { path, tag, canonical }
}

fn parse_tag_token(token: &str) -> Option<Tag> {
    if token.len() != 4 || !token.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let raw = u16::from_str_radix(token, 16).ok()?;
    Some(Tag(raw))
}

pub(crate) fn parse_op_line(line: &str) -> OpParse {
    let raw_trimmed = line.trim_end_matches(['\r', '\n']);
    let trimmed = raw_trimmed.trim();
    if trimmed.is_empty() {
        return OpParse::NotOp;
    }
    let Some(first) = trimmed.split_whitespace().next() else {
        return OpParse::NotOp;
    };
    let upper = first.to_ascii_uppercase();
    match upper.as_str() {
        "PUT" => parse_put(trimmed),
        "CUT" | "DEL" | "DELETE" => parse_cut(trimmed, &upper),
        "MOVE" | "MOV" => parse_move(trimmed, &upper),
        "REPLACE" => parse_replace(trimmed),
        "EOF" => parse_eof(trimmed),
        _ => OpParse::NotOp,
    }
}

fn parse_replace(trimmed: &str) -> OpParse {
    if trimmed.eq_ignore_ascii_case("REPLACE") {
        OpParse::Ok {
            header: OpHeader::Replace,
            canonical: "REPLACE".to_string(),
        }
    } else if trimmed.to_ascii_uppercase().starts_with("REPLACE") {
        OpParse::Malformed {
            message: "malformed REPLACE; use `REPLACE` on its own line".to_string(),
        }
    } else {
        OpParse::NotOp
    }
}

fn parse_eof(trimmed: &str) -> OpParse {
    if trimmed.eq_ignore_ascii_case("EOF") {
        OpParse::Ok {
            header: OpHeader::Eof,
            canonical: "EOF".to_string(),
        }
    } else if trimmed.to_ascii_uppercase().starts_with("EOF") {
        OpParse::Malformed {
            message: "malformed EOF; use `EOF` on its own line".to_string(),
        }
    } else {
        OpParse::NotOp
    }
}

fn parse_put(trimmed: &str) -> OpParse {
    let rest = &trimmed[3..];
    if !rest.starts_with(char::is_whitespace) {
        return OpParse::NotOp;
    }
    let rest = rest.trim();
    let (body, _had_trailing_colon) = strip_trailing_colon(rest);
    let (range_part, reg) = split_put_reg(body);
    let Some(range) = parse_range_lenient(range_part) else {
        return OpParse::Malformed {
            message: messages::BAD_RANGE.to_string(),
        };
    };
    let mut canonical = format!("PUT {}.={}", range.start, range.end);
    if let Some(r) = reg {
        canonical.push_str(&format!(":{r}"));
    }
    canonical.push(':');
    OpParse::Ok {
        header: OpHeader::Put {
            range,
            reg: reg.map(Reg),
        },
        canonical,
    }
}

fn parse_cut(trimmed: &str, kw: &str) -> OpParse {
    let rest = &trimmed[kw.len()..];
    if !rest.starts_with(char::is_whitespace) {
        if rest.is_empty() {
            return OpParse::Malformed {
                message: messages::BAD_RANGE.to_string(),
            };
        }
        return OpParse::Malformed {
            message: messages::BAD_RANGE.to_string(),
        };
    }
    let rest = rest.trim();
    let (body, _had_trailing_colon) = strip_trailing_colon(rest);
    let Some(range) = parse_range_lenient(body) else {
        return OpParse::Malformed {
            message: messages::BAD_RANGE.to_string(),
        };
    };
    let canonical = format!("CUT {}.={}", range.start, range.end);
    OpParse::Ok {
        header: OpHeader::Cut { range },
        canonical,
    }
}

fn parse_move(trimmed: &str, kw: &str) -> OpParse {
    let rest = &trimmed[kw.len()..];
    if !rest.starts_with(char::is_whitespace) {
        if rest.is_empty() {
            return OpParse::Malformed {
                message: messages::BAD_RANGE.to_string(),
            };
        }
        return OpParse::Malformed {
            message: messages::BAD_RANGE.to_string(),
        };
    }
    let rest = rest.trim();
    let (body, _had_trailing_colon) = strip_trailing_colon(rest);
    let Some((left, right)) = split_move_arrow(body) else {
        return OpParse::Malformed {
            message: "bad MOVE; use `MOVE a.=b > c`".to_string(),
        };
    };
    let Some(src) = parse_range_lenient(left.trim()) else {
        return OpParse::Malformed {
            message: messages::BAD_RANGE.to_string(),
        };
    };
    let dst_str = right.trim();
    let Some(dst) = parse_u32(dst_str) else {
        return OpParse::Malformed {
            message: "bad MOVE destination line".to_string(),
        };
    };
    let canonical = format!("MOVE {}.={} > {}", src.start, src.end, dst);
    OpParse::Ok {
        header: OpHeader::Move { src, dst },
        canonical,
    }
}

fn split_move_arrow(s: &str) -> Option<(&str, &str)> {
    let idx = s.rfind('>')?;
    Some((&s[..idx], &s[idx + 1..]))
}

fn strip_trailing_colon(s: &str) -> (&str, bool) {
    let t = s.trim_end();
    if let Some(stripped) = t.strip_suffix(':') {
        (stripped.trim_end(), true)
    } else {
        (t, false)
    }
}

fn split_put_reg(body: &str) -> (&str, Option<char>) {
    let bytes = body.as_bytes();
    if bytes.len() >= 2 && bytes[bytes.len() - 2] == b':' {
        let c = bytes[bytes.len() - 1] as char;
        if c.is_ascii_alphabetic() {
            return (&body[..bytes.len() - 2], Some(c));
        }
    }
    (body, None)
}

fn parse_u32(s: &str) -> Option<u32> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse::<u32>().ok().filter(|&n| n >= 1)
}

pub(crate) fn parse_range_lenient(s: &str) -> Option<Range> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    let owned;
    let t = if t.chars().any(|c| matches!(c, '\u{2013}' | '\u{2014}' | '\u{2212}')) {
        owned = t
            .chars()
            .map(|c| match c {
                '\u{2013}' | '\u{2014}' | '\u{2212}' => '-',
                _ => c,
            })
            .collect::<String>();
        owned.as_str()
    } else {
        t
    };

    if let Some((a, b)) = split_once(t, ".=") {
        let start = parse_u32(a.trim())?;
        let end = parse_u32(b.trim())?;
        return Some(Range::new(start, end));
    }
    if let Some((a, b)) = split_once(t, "..") {
        let start = parse_u32(a.trim())?;
        let end = parse_u32(b.trim())?;
        return Some(Range::new(start, end));
    }
    if let Some((a, k)) = split_once(t, ":+") {
        let start = parse_u32(a.trim())?;
        let k = parse_u32(k.trim())?;
        let end = start.checked_add(k)?;
        return Some(Range::new(start, end));
    }
    if let Some(a) = t.strip_suffix(':') {
        let start = parse_u32(a.trim())?;
        return Some(Range::new(start, start));
    }
    if let Some((a, b)) = split_once(t, ":=") {
        let start = parse_u32(a.trim())?;
        let end = parse_u32(b.trim())?;
        return Some(Range::new(start, end));
    }
    if let Some((a, b)) = split_once(t, "-=") {
        let start = parse_u32(a.trim())?;
        let end = parse_u32(b.trim())?;
        return Some(Range::new(start, end));
    }
    for sep in ["-", ":", ",", " "] {
        if let Some((a, b)) = split_once(t, sep) {
            if a.trim().is_empty() || b.trim().is_empty() {
                continue;
            }
            if !is_uint(a.trim()) || !is_uint(b.trim()) {
                continue;
            }
            let start = parse_u32(a.trim())?;
            let end = parse_u32(b.trim())?;
            return Some(Range::new(start, end));
        }
    }
    if let Some(n) = parse_u32(t) {
        return Some(Range::new(n, n));
    }
    None
}

fn is_uint(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn split_once<'a>(s: &'a str, pat: &str) -> Option<(&'a str, &'a str)> {
    let idx = s.find(pat)?;
    Some((&s[..idx], &s[idx + pat.len()..]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::OpHeader;

    fn r(a: u32, b: u32) -> Range {
        Range::new(a, b)
    }

    #[test]
    fn put_canonical() {
        let p = parse_op_line("PUT 10.=12:");
        match p {
            OpParse::Ok {
                header: OpHeader::Put { range, reg },
                canonical,
            } => {
                assert_eq!(range, r(10, 12));
                assert_eq!(reg, None);
                assert_eq!(canonical, "PUT 10.=12:");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn put_lenient_forms() {
        for input in [
            "PUT 120-134:",
            "PUT 120..134:",
            "PUT 120:134:",
            "PUT 120,134:",
            "PUT 120 134:",
        ] {
            match parse_op_line(input) {
                OpParse::Ok {
                    header: OpHeader::Put { range, .. },
                    canonical,
                } => {
                    assert_eq!(range, r(120, 134), "{input}");
                    assert_eq!(canonical, "PUT 120.=134:");
                }
                other => panic!("{input} => {other:?}"),
            }
        }
    }

    #[test]
    fn put_plus_k() {
        match parse_op_line("PUT 120:+2:") {
            OpParse::Ok {
                header: OpHeader::Put { range, .. },
                canonical,
            } => {
                assert_eq!(range, r(120, 122));
                assert_eq!(canonical, "PUT 120.=122:");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn put_point() {
        match parse_op_line("PUT 120:") {
            OpParse::Ok {
                header: OpHeader::Put { range, .. },
                canonical,
            } => {
                assert_eq!(range, r(120, 120));
                assert_eq!(canonical, "PUT 120.=120:");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn cut_trailing_colon() {
        match parse_op_line("CUT 1.=3:") {
            OpParse::Ok {
                header: OpHeader::Cut { range },
                canonical,
            } => {
                assert_eq!(range, r(1, 3));
                assert_eq!(canonical, "CUT 1.=3");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn move_arrow() {
        match parse_op_line("MOVE 1.=2 > 10") {
            OpParse::Ok {
                header: OpHeader::Move { src, dst },
                canonical,
            } => {
                assert_eq!(src, r(1, 2));
                assert_eq!(dst, 10);
                assert_eq!(canonical, "MOVE 1.=2 > 10");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn header_basic() {
        match parse_header("[src/lib.rs#7C1E]") {
            HeaderParse::Ok { path, tag, canonical } => {
                assert_eq!(path, "src/lib.rs");
                assert_eq!(tag.unwrap().0, 0x7C1E);
                assert_eq!(canonical, "[src/lib.rs#7C1E]");
            }
            other => panic!("{other:?}"),
        }
    }
}
