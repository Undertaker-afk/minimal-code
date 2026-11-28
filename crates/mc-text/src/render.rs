//! Read-tool rendering: `[path#TAG]` header, unpadded `N:TEXT` rows, gap rows, footers.

use std::fmt::Write as _;

use mc_core::Tag;

use crate::Eol;

/// Default display cap for a line of text, in bytes (PLAN.md §7.1.2).
pub const DEFAULT_MAX_COLS: usize = 400;

/// Inclusive 1-based line span.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct LineRange {
    pub start: u32,
    pub end: u32,
}

impl LineRange {
    pub fn new(start: u32, end: u32) -> Self {
        if start <= end {
            Self { start, end }
        } else {
            Self { start: end, end: start }
        }
    }
}

/// Header fields shared by a read and a post-edit preview.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ReadHeader<'a> {
    pub path: &'a str,
    pub tag: Tag,
    pub eol: Eol,
}

/// Printed only when the read did not show everything the caller meant to show.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Continuation<'a> {
    pub total_lines: u32,
    /// Selector suffix, including the colon, for example `:184-483`.
    pub next: &'a str,
}

/// Options for [`render_read`]. `max_cols == 0` selects [`DEFAULT_MAX_COLS`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ReadOpts<'a> {
    pub max_cols: usize,
    pub raw: bool,
    pub final_newline: bool,
    pub continuation: Option<Continuation<'a>>,
}

impl<'a> ReadOpts<'a> {
    pub fn numbered(max_cols: usize) -> Self {
        Self {
            max_cols,
            raw: false,
            final_newline: true,
            continuation: None,
        }
    }
}

/// Rendered read body plus which lines were fully shown.
///
/// `truncated` lines were cut at `max_cols` and are absent from `seen`. The edit engine treats
/// them as not fully seen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadOutput {
    pub text: String,
    pub seen: Vec<LineRange>,
    pub truncated: Vec<u32>,
}

/// `[path#TAG]`, or `[path#TAG crlf]` when the file on disk is CRLF.
///
/// `status`, when non-empty, is appended after the bracket (`[path#TAG] ok`).
pub fn format_header(header: &ReadHeader<'_>, status: Option<&str>) -> String {
    let mut out = format!("[{}#{}", header.path, header.tag);
    if header.eol == Eol::Crlf {
        out.push_str(" crlf");
    }
    out.push(']');
    if let Some(status) = status.filter(|s| !s.is_empty()) {
        out.push(' ');
        out.push_str(status);
    }
    out
}

/// One `N:TEXT` row. Returns whether the text was cut.
///
/// A cut line keeps a char-boundary prefix of at most `max_cols` bytes and then
/// `…[+N bytes; :raw]`, where `N` is the number of bytes omitted.
pub fn format_read_row(line_no: u32, text: &str, max_cols: usize) -> (String, bool) {
    if text.len() <= max_cols {
        (format!("{line_no}:{text}"), false)
    } else {
        let kept = byte_prefix(text, max_cols);
        let omitted = text.len() - kept.len();
        (format!("{line_no}:{kept}…[+{omitted} bytes; :raw]"), true)
    }
}

/// Longest prefix of `text` whose byte length is ≤ `max_bytes` and ends on a char boundary.
pub fn byte_prefix(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Sort, clamp, and merge overlapping or adjacent ranges. Line numbers are 1-based.
///
/// An empty input means "the whole file": one span `1..=line_count`, or nothing when the file
/// is empty. Ranges that fall entirely past `line_count` are dropped.
pub fn merge_ranges(ranges: &[LineRange], line_count: u32) -> Vec<LineRange> {
    if line_count == 0 {
        return Vec::new();
    }
    if ranges.is_empty() {
        return vec![LineRange {
            start: 1,
            end: line_count,
        }];
    }
    let mut spans: Vec<LineRange> = ranges
        .iter()
        .filter_map(|range| clamp_range(*range, line_count))
        .collect();
    spans.sort_by_key(|range| (range.start, range.end));
    let mut merged: Vec<LineRange> = Vec::with_capacity(spans.len());
    for range in spans {
        if let Some(last) = merged.last_mut()
            && range.start <= last.end.saturating_add(1)
        {
            last.end = last.end.max(range.end);
            continue;
        }
        merged.push(range);
    }
    merged
}

fn clamp_range(range: LineRange, line_count: u32) -> Option<LineRange> {
    if range.start == 0 || range.end == 0 || line_count == 0 {
        return None;
    }
    let (start, end) = if range.start <= range.end {
        (range.start, range.end)
    } else {
        (range.end, range.start)
    };
    if start > line_count {
        return None;
    }
    Some(LineRange {
        start,
        end: end.min(line_count),
    })
}

/// Selector for the next window after `last_shown`, or `None` when nothing remains.
pub fn next_page_selector(last_shown: u32, total: u32, window: u32) -> Option<String> {
    if window == 0 || last_shown >= total {
        return None;
    }
    let start = last_shown + 1;
    let end = start.saturating_add(window - 1).min(total);
    Some(format!(":{start}-{end}"))
}

/// Render a read result.
///
/// Numbered mode prints the header, `N:TEXT` rows, a single `…` row for each gap between
/// ranges, and a footer when `opts.continuation` is set. Raw mode prints LF display text with
/// no header, numbers, column cap, or footer. A whole-file raw read keeps `final_newline`;
/// a partial raw read ends every shown line with `\n` and still marks gaps with `…`.
pub fn render_read(
    header: &ReadHeader<'_>,
    lines: &[impl AsRef<str>],
    ranges: &[LineRange],
    opts: &ReadOpts<'_>,
) -> ReadOutput {
    let line_count = lines.len() as u32;
    let shown = merge_ranges(ranges, line_count);
    let max_cols = if opts.max_cols == 0 {
        DEFAULT_MAX_COLS
    } else {
        opts.max_cols
    };
    let whole = ranges.is_empty() || (shown.len() == 1 && shown[0].start == 1 && shown[0].end == line_count);

    let mut text = String::new();
    let mut seen = Vec::new();
    let mut truncated = Vec::new();

    if opts.raw {
        render_raw(&mut text, &mut seen, lines, &shown, opts.final_newline, whole);
    } else {
        let _ = writeln!(text, "{}", format_header(header, None));
        for (i, range) in shown.iter().enumerate() {
            if i > 0 {
                text.push_str("…\n");
            }
            for n in range.start..=range.end {
                let line = lines[(n as usize) - 1].as_ref();
                push_numbered(&mut text, &mut seen, &mut truncated, n, line, max_cols);
            }
        }
        if let Some(cont) = opts.continuation {
            let _ = writeln!(text, "[{} lines; more: {}]", cont.total_lines, cont.next);
        }
    }

    ReadOutput { text, seen, truncated }
}

fn render_raw(
    text: &mut String,
    seen: &mut Vec<LineRange>,
    lines: &[impl AsRef<str>],
    shown: &[LineRange],
    final_newline: bool,
    whole: bool,
) {
    if whole {
        for (i, line) in lines.iter().enumerate() {
            if i > 0 {
                text.push('\n');
            }
            text.push_str(line.as_ref());
        }
        if final_newline && !lines.is_empty() {
            text.push('\n');
        }
        if !lines.is_empty() {
            seen.push(LineRange {
                start: 1,
                end: lines.len() as u32,
            });
        }
        return;
    }
    for (i, range) in shown.iter().enumerate() {
        if i > 0 {
            text.push_str("…\n");
        }
        for n in range.start..=range.end {
            text.push_str(lines[(n as usize) - 1].as_ref());
            text.push('\n');
            push_seen(seen, n);
        }
    }
}

pub(crate) fn push_numbered(
    text: &mut String,
    seen: &mut Vec<LineRange>,
    truncated: &mut Vec<u32>,
    n: u32,
    line: &str,
    max_cols: usize,
) {
    let (row, cut) = format_read_row(n, line, max_cols);
    text.push_str(&row);
    text.push('\n');
    if cut {
        truncated.push(n);
    } else {
        push_seen(seen, n);
    }
}

pub(crate) fn push_seen(seen: &mut Vec<LineRange>, n: u32) {
    if let Some(last) = seen.last_mut()
        && last.end.saturating_add(1) == n
    {
        last.end = n;
        return;
    }
    seen.push(LineRange { start: n, end: n });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Eol;

    fn header<'a>(path: &'a str, tag: u16, eol: Eol) -> ReadHeader<'a> {
        ReadHeader {
            path,
            tag: Tag(tag),
            eol,
        }
    }

    #[test]
    fn numbered_rows_are_unpadded_and_keep_tabs() {
        let body = ["\tfn apply() {", "\t\tlet x = 1;"];
        let out = render_read(
            &header("src/apply.rs", 0x7C1E, Eol::Lf),
            &body,
            &[],
            &ReadOpts::numbered(400),
        );
        assert_eq!(out.text, "[src/apply.rs#7C1E]\n1:\tfn apply() {\n2:\t\tlet x = 1;\n");
        assert_eq!(out.seen, vec![LineRange { start: 1, end: 2 }]);
        assert!(out.truncated.is_empty());
    }

    #[test]
    fn crlf_marker_and_line_twelve_unpadded() {
        let body: Vec<String> = (1..=12).map(|n| format!("L{n}")).collect();
        let out = render_read(
            &header("a.rs", 0x00AB, Eol::Crlf),
            &body,
            &[LineRange::new(12, 12)],
            &ReadOpts::numbered(400),
        );
        assert_eq!(out.text, "[a.rs#00AB crlf]\n12:L12\n");
    }

    #[test]
    fn multi_range_gap_and_footer() {
        let body: Vec<String> = (1..=1417).map(|n| format!("L{n}")).collect();
        let opts = ReadOpts {
            max_cols: 400,
            raw: false,
            final_newline: true,
            continuation: Some(Continuation {
                total_lines: 1417,
                next: ":184-483",
            }),
        };
        let out = render_read(
            &header("crates/edit/src/apply.rs", 0x7C1E, Eol::Lf),
            &body,
            &[LineRange::new(120, 121), LineRange::new(183, 183)],
            &opts,
        );
        assert_eq!(
            out.text,
            "[crates/edit/src/apply.rs#7C1E]\n120:L120\n121:L121\n…\n183:L183\n[1417 lines; more: :184-483]\n"
        );
        assert_eq!(
            out.seen,
            vec![LineRange { start: 120, end: 121 }, LineRange { start: 183, end: 183 }]
        );
    }

    #[test]
    fn adjacent_ranges_merge_and_whole_file_has_no_gap() {
        let body = ["a", "b", "c", "d"];
        let out = render_read(
            &header("a", 1, Eol::Lf),
            &body,
            &[LineRange::new(1, 2), LineRange::new(3, 4)],
            &ReadOpts::numbered(400),
        );
        assert_eq!(out.text, "[a#0001]\n1:a\n2:b\n3:c\n4:d\n");
        assert_eq!(
            merge_ranges(&[LineRange::new(4, 2), LineRange::new(8, 8)], 5),
            vec![LineRange { start: 2, end: 4 }]
        );
    }

    #[test]
    fn column_cap_counts_omitted_bytes_and_keeps_char_boundaries() {
        let (row, cut) = format_read_row(3, "abcdef", 4);
        assert!(cut);
        assert_eq!(row, "3:abcd…[+2 bytes; :raw]");

        let (row, cut) = format_read_row(1, "éé", 1);
        assert!(cut);
        assert_eq!(row, "1:…[+4 bytes; :raw]");
        assert_eq!("é".len(), 2);

        let body = ["abcdEFGH"];
        let out = render_read(&header("p", 1, Eol::Lf), &body, &[], &ReadOpts::numbered(4));
        assert_eq!(out.truncated, vec![1]);
        assert!(out.seen.is_empty());
        assert_eq!(out.text, "[p#0001]\n1:abcd…[+4 bytes; :raw]\n");
    }

    #[test]
    fn no_footer_when_the_caller_omits_it() {
        let body = ["a", "b", "c"];
        let out = render_read(
            &header("p", 1, Eol::Lf),
            &body,
            &[LineRange::new(2, 2)],
            &ReadOpts::numbered(400),
        );
        assert_eq!(out.text, "[p#0001]\n2:b\n");
    }

    #[test]
    fn raw_whole_file_respects_final_newline_and_skips_the_header() {
        let body = ["a", "b"];
        let mut opts = ReadOpts::numbered(4);
        opts.raw = true;
        opts.final_newline = false;
        let out = render_read(&header("p", 1, Eol::Crlf), &body, &[], &opts);
        assert_eq!(out.text, "a\nb");
        assert_eq!(out.seen, vec![LineRange { start: 1, end: 2 }]);

        opts.final_newline = true;
        let out = render_read(&header("p", 1, Eol::Lf), &body, &[], &opts);
        assert_eq!(out.text, "a\nb\n");
    }

    #[test]
    fn raw_partial_marks_gaps_without_numbers() {
        let body = ["a", "b", "c", "d"];
        let mut opts = ReadOpts::numbered(1);
        opts.raw = true;
        let out = render_read(
            &header("p", 1, Eol::Lf),
            &body,
            &[LineRange::new(1, 1), LineRange::new(4, 4)],
            &opts,
        );
        assert_eq!(out.text, "a\n…\nd\n");
        assert!(out.truncated.is_empty());
    }

    #[test]
    fn empty_file_is_a_header_only() {
        let body: [&str; 0] = [];
        let out = render_read(&header("p", 0, Eol::Lf), &body, &[], &ReadOpts::numbered(400));
        assert_eq!(out.text, "[p#0000]\n");
        assert!(out.seen.is_empty());
    }

    #[test]
    fn next_page_selector_window() {
        assert_eq!(next_page_selector(183, 1417, 300).as_deref(), Some(":184-483"));
        assert_eq!(next_page_selector(1417, 1417, 300), None);
        assert_eq!(next_page_selector(1400, 1417, 300).as_deref(), Some(":1401-1417"));
    }
}
