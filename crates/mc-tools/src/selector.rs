//! Suffix selectors on a `read` path (PLAN.md §7.1.1). Literal paths are decided by the resolver,
//! which stats the full string before calling [`split_selector`].

/// No suffix: a file is a windowed read, a directory is a depth-2 tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Selector {
    Plain,
    Outline,
    Sym(String),
    /// `:all`, `:all:N`, `:all:N-M` (directories).
    DirAll {
        start: u32,
        end: Option<u32>,
    },
    File {
        raw: bool,
        spec: RangeSpec,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RangeSpec {
    /// Whole file, capped at the default window.
    All,
    /// `:N` and `:N-` — `window` lines from `start`.
    Window { start: u32 },
    /// `:A-B` — inclusive, later padded by one line before and three after.
    Span { start: u32, end: u32 },
    /// `:A+C` — exactly `count` lines from `start`.
    Count { start: u32, count: u32 },
    /// `:-K` — the last `k` lines.
    Tail(u32),
    /// `:A-B,C-D,…` — exact, no context pad.
    Multi(Vec<Exact>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Exact {
    Line(u32),
    Range(u32, u32),
    Count { start: u32, count: u32 },
    Tail(u32),
}

impl Selector {
    /// Suffix as the model wrote it, including the leading colon. Empty for [`Selector::Plain`].
    pub(crate) fn suffix(&self) -> String {
        match self {
            Selector::Plain => String::new(),
            Selector::Outline => ":outline".to_owned(),
            Selector::Sym(name) => format!(":sym:{name}"),
            Selector::DirAll { start, end } => match (*start, *end) {
                (1, None) => ":all".to_owned(),
                (start, None) => format!(":all:{start}"),
                (start, Some(end)) => format!(":all:{start}-{end}"),
            },
            Selector::File { raw, spec } => {
                let mut out = match spec {
                    RangeSpec::All => String::new(),
                    other => format!(":{other}"),
                };
                if *raw {
                    out.push_str(":raw");
                }
                out
            }
        }
    }
}

impl std::fmt::Display for RangeSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RangeSpec::All => Ok(()),
            RangeSpec::Window { start } => write!(f, "{start}"),
            RangeSpec::Span { start, end } => write!(f, "{start}-{end}"),
            RangeSpec::Count { start, count } => write!(f, "{start}+{count}"),
            RangeSpec::Tail(k) => write!(f, "-{k}"),
            RangeSpec::Multi(parts) => {
                for (i, part) in parts.iter().enumerate() {
                    if i > 0 {
                        write!(f, ",")?;
                    }
                    write!(f, "{part}")?;
                }
                Ok(())
            }
        }
    }
}

impl std::fmt::Display for Exact {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Exact::Line(n) => write!(f, "{n}"),
            Exact::Range(a, b) => write!(f, "{a}-{b}"),
            Exact::Count { start, count } => write!(f, "{start}+{count}"),
            Exact::Tail(k) => write!(f, "-{k}"),
        }
    }
}

/// Split `spec` into `(path, selector)` at the longest valid selector suffix.
///
/// The caller must stat `spec` itself first. A file named `a:1-2` never reaches this with that
/// full string when the stat hit; this only interprets a trailing selector.
pub(crate) fn split_selector(spec: &str) -> Vec<(String, Selector)> {
    let mut out = Vec::new();
    for (i, ch) in spec.char_indices() {
        if ch == ':' && i > 0 {
            let tail = &spec[i + 1..];
            if let Some(selector) = parse_selector(tail) {
                out.push((spec[..i].to_owned(), selector));
            }
        }
    }
    out
}

fn parse_selector(tail: &str) -> Option<Selector> {
    if tail.is_empty() {
        return None;
    }
    if tail == "raw" {
        return Some(Selector::File {
            raw: true,
            spec: RangeSpec::All,
        });
    }
    let (body, raw) = match tail.strip_suffix(":raw") {
        Some(body) if !body.is_empty() => (body, true),
        _ => (tail, false),
    };
    if !raw {
        if body == "outline" {
            return Some(Selector::Outline);
        }
        if let Some(name) = body.strip_prefix("sym:") {
            if name.is_empty() || name.chars().any(char::is_control) {
                return None;
            }
            return Some(Selector::Sym(name.to_owned()));
        }
        if body == "all" || body.starts_with("all:") {
            return parse_all(body);
        }
    }
    let spec = parse_range_spec(body)?;
    Some(Selector::File { raw, spec })
}

fn parse_all(body: &str) -> Option<Selector> {
    if body == "all" {
        return Some(Selector::DirAll { start: 1, end: None });
    }
    let rest = body.strip_prefix("all:")?;
    if let Some((a, b)) = rest.split_once('-') {
        let mut start = parse_nz(a)?;
        if b.is_empty() {
            return Some(Selector::DirAll { start, end: None });
        }
        let mut end = parse_nz(b)?;
        if end < start {
            std::mem::swap(&mut start, &mut end);
        }
        return Some(Selector::DirAll { start, end: Some(end) });
    }
    let start = parse_nz(rest)?;
    Some(Selector::DirAll { start, end: None })
}

fn parse_range_spec(body: &str) -> Option<RangeSpec> {
    if body.contains(',') {
        let mut parts = Vec::new();
        for piece in body.split(',') {
            if piece.is_empty() {
                return None;
            }
            parts.push(parse_exact(piece)?);
        }
        if parts.is_empty() {
            return None;
        }
        return Some(RangeSpec::Multi(parts));
    }
    match parse_one(body)? {
        One::Window(start) => Some(RangeSpec::Window { start }),
        One::Span { start, end } => Some(RangeSpec::Span { start, end }),
        One::Count { start, count } => Some(RangeSpec::Count { start, count }),
        One::Tail(k) => Some(RangeSpec::Tail(k)),
    }
}

enum One {
    Window(u32),
    Span { start: u32, end: u32 },
    Count { start: u32, count: u32 },
    Tail(u32),
}

fn parse_one(s: &str) -> Option<One> {
    if let Some(k) = s.strip_prefix('-') {
        return Some(One::Tail(parse_nz(k)?));
    }
    if let Some((a, c)) = s.split_once('+') {
        return Some(One::Count {
            start: parse_nz(a)?,
            count: parse_nz(c)?,
        });
    }
    if let Some((a, b)) = s.split_once('-') {
        let start = parse_nz(a)?;
        if b.is_empty() {
            return Some(One::Window(start));
        }
        let mut end = parse_nz(b)?;
        let mut start = start;
        if end < start {
            std::mem::swap(&mut start, &mut end);
        }
        return Some(One::Span { start, end });
    }
    Some(One::Window(parse_nz(s)?))
}

/// A comma-list member. A bare number is one line, not a 300-line window.
fn parse_exact(s: &str) -> Option<Exact> {
    if let Some(k) = s.strip_prefix('-') {
        return Some(Exact::Tail(parse_nz(k)?));
    }
    if let Some((a, c)) = s.split_once('+') {
        return Some(Exact::Count {
            start: parse_nz(a)?,
            count: parse_nz(c)?,
        });
    }
    if let Some((a, b)) = s.split_once('-') {
        if b.is_empty() {
            return None;
        }
        let mut start = parse_nz(a)?;
        let mut end = parse_nz(b)?;
        if end < start {
            std::mem::swap(&mut start, &mut end);
        }
        return Some(Exact::Range(start, end));
    }
    Some(Exact::Line(parse_nz(s)?))
}

fn parse_nz(s: &str) -> Option<u32> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: u32 = s.parse().ok()?;
    if n == 0 { None } else { Some(n) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(spec: &str) -> Selector {
        split_selector(spec).into_iter().next().expect("selector").1
    }

    #[test]
    fn parses_every_file_suffix() {
        assert_eq!(
            first("a.rs:12"),
            Selector::File {
                raw: false,
                spec: RangeSpec::Window { start: 12 }
            }
        );
        assert_eq!(
            first("a.rs:12-"),
            Selector::File {
                raw: false,
                spec: RangeSpec::Window { start: 12 }
            }
        );
        assert_eq!(
            first("a.rs:4-5"),
            Selector::File {
                raw: false,
                spec: RangeSpec::Span { start: 4, end: 5 }
            }
        );
        assert_eq!(
            first("a.rs:8-4"),
            Selector::File {
                raw: false,
                spec: RangeSpec::Span { start: 4, end: 8 }
            }
        );
        assert_eq!(
            first("a.rs:4+2"),
            Selector::File {
                raw: false,
                spec: RangeSpec::Count { start: 4, count: 2 }
            }
        );
        assert_eq!(
            first("a.rs:-3"),
            Selector::File {
                raw: false,
                spec: RangeSpec::Tail(3)
            }
        );
        assert_eq!(
            first("a.rs:5-9,40-60"),
            Selector::File {
                raw: false,
                spec: RangeSpec::Multi(vec![Exact::Range(5, 9), Exact::Range(40, 60)])
            }
        );
        assert_eq!(
            first("a.rs:1-2,4"),
            Selector::File {
                raw: false,
                spec: RangeSpec::Multi(vec![Exact::Range(1, 2), Exact::Line(4)])
            }
        );
        assert_eq!(
            first("a.rs:raw"),
            Selector::File {
                raw: true,
                spec: RangeSpec::All
            }
        );
        assert_eq!(
            first("a.rs:2-3:raw"),
            Selector::File {
                raw: true,
                spec: RangeSpec::Span { start: 2, end: 3 }
            }
        );
        assert_eq!(first("a.rs:outline"), Selector::Outline);
        assert_eq!(first("a.rs:sym:apply"), Selector::Sym("apply".to_owned()));
        assert_eq!(first("dir:all"), Selector::DirAll { start: 1, end: None });
        assert_eq!(first("dir:all:2-4"), Selector::DirAll { start: 2, end: Some(4) });
    }

    #[test]
    fn longest_selector_wins_the_split() {
        let splits = split_selector("foo:10-20:raw");
        assert_eq!(splits[0].0, "foo");
        assert!(matches!(
            splits[0].1,
            Selector::File {
                raw: true,
                spec: RangeSpec::Span { start: 10, end: 20 }
            }
        ));
    }

    #[test]
    fn rejects_noise() {
        assert!(split_selector("foo:bar").is_empty());
        assert!(split_selector("foo:0-3").is_empty());
        assert!(split_selector("foo:1-2,").is_empty());
        assert!(split_selector("foo:sym:").is_empty());
    }
}
