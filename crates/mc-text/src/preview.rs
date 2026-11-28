//! Compact post-edit preview (PLAN.md §3.5, §7.3.5).
//!
//! Rows use the current file's line numbers. Removed lines are not shown. An added run longer
//! than [`ADDED_RUN_LIMIT`] collapses to the first and last [`ADDED_RUN_EDGE`] lines with a `…` row.

use std::fmt::Write as _;

use crate::LineRange;
use crate::render::{DEFAULT_MAX_COLS, ReadHeader, format_header, push_numbered};

/// Added runs longer than this collapse.
pub const ADDED_RUN_LIMIT: u32 = 5;
/// How many lines of a collapsed run to keep at each end.
pub const ADDED_RUN_EDGE: u32 = 2;

/// One change, in the numbering of the file *after* the edit.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PreviewEdit {
    /// Inclusive span of lines that this edit introduced.
    Added { start: u32, end: u32 },
    /// A deletion whose next surviving line is `following`.
    ///
    /// `following == line_count + 1` means the deletion sits at end of file.
    Deleted { following: u32 },
}

/// Preview text and the lines whose text actually appears (collapsed middles are omitted).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewOutput {
    pub text: String,
    pub shown: Vec<LineRange>,
    pub truncated: Vec<u32>,
}

#[derive(Clone, Debug)]
struct Window {
    start: u32,
    end: u32,
    added: Vec<(u32, u32)>,
}

/// Render the changed region ±1 line.
///
/// `status` is the word after the header (`ok` → `[path#TAG] ok`). `max_cols == 0` uses
/// [`DEFAULT_MAX_COLS`]. Collapsed added lines are not included in `shown`; the edit engine
/// still marks lines the model wrote as seen.
pub fn render_preview(
    header: &ReadHeader<'_>,
    status: Option<&str>,
    lines: &[impl AsRef<str>],
    edits: &[PreviewEdit],
    max_cols: usize,
) -> PreviewOutput {
    let line_count = lines.len() as u32;
    let max_cols = if max_cols == 0 { DEFAULT_MAX_COLS } else { max_cols };
    let windows = windows_for(edits, line_count);

    let mut text = String::new();
    let _ = writeln!(text, "{}", format_header(header, status));
    let mut shown = Vec::new();
    let mut truncated = Vec::new();

    for (i, window) in windows.iter().enumerate() {
        if i > 0 {
            text.push_str("…\n");
        }
        render_window(&mut text, &mut shown, &mut truncated, lines, window, max_cols);
    }

    PreviewOutput { text, shown, truncated }
}

fn windows_for(edits: &[PreviewEdit], line_count: u32) -> Vec<Window> {
    let mut windows = Vec::new();
    for edit in edits {
        if let Some(window) = window_for(*edit, line_count) {
            windows.push(window);
        }
    }
    windows.sort_by_key(|window| (window.start, window.end));
    let mut merged: Vec<Window> = Vec::new();
    for window in windows {
        if let Some(last) = merged.last_mut()
            && window.start <= last.end.saturating_add(1)
        {
            last.end = last.end.max(window.end);
            last.added.extend(window.added);
            coalesce(&mut last.added);
            continue;
        }
        merged.push(window);
    }
    merged
}

fn window_for(edit: PreviewEdit, line_count: u32) -> Option<Window> {
    match edit {
        PreviewEdit::Added { start, end } => {
            let (start, end) = ordered(start, end);
            if start == 0 || end == 0 || line_count == 0 || start > line_count {
                return None;
            }
            let end = end.min(line_count);
            let wstart = if start <= 1 { 1 } else { start - 1 };
            let wend = end.saturating_add(1).min(line_count);
            Some(Window {
                start: wstart,
                end: wend,
                added: vec![(start, end)],
            })
        }
        PreviewEdit::Deleted { following } => {
            if line_count == 0 || following == 0 {
                return None;
            }
            let (start, end) = if following <= 1 {
                (1, 1)
            } else if following > line_count {
                (line_count, line_count)
            } else {
                (following - 1, following)
            };
            Some(Window {
                start,
                end,
                added: Vec::new(),
            })
        }
    }
}

fn ordered(start: u32, end: u32) -> (u32, u32) {
    if start <= end { (start, end) } else { (end, start) }
}

fn coalesce(runs: &mut Vec<(u32, u32)>) {
    if runs.is_empty() {
        return;
    }
    runs.sort_by_key(|run| (run.0, run.1));
    let mut out: Vec<(u32, u32)> = Vec::with_capacity(runs.len());
    for (start, end) in runs.drain(..) {
        if let Some(last) = out.last_mut()
            && start <= last.1.saturating_add(1)
        {
            last.1 = last.1.max(end);
            continue;
        }
        out.push((start, end));
    }
    *runs = out;
}

fn render_window(
    text: &mut String,
    shown: &mut Vec<LineRange>,
    truncated: &mut Vec<u32>,
    lines: &[impl AsRef<str>],
    window: &Window,
    max_cols: usize,
) {
    let mut n = window.start;
    let mut ri = 0usize;
    while n <= window.end {
        if ri < window.added.len() && n > window.added[ri].1 {
            ri += 1;
            continue;
        }
        if ri < window.added.len() {
            let (a, b) = window.added[ri];
            if n >= a && n <= b {
                let len = b - a + 1;
                if len > ADDED_RUN_LIMIT && n == a {
                    emit_collapsed(text, shown, truncated, lines, a, b, max_cols);
                    n = b.saturating_add(1);
                    ri += 1;
                    continue;
                }
            }
        }
        emit_line(text, shown, truncated, lines, n, max_cols);
        n += 1;
    }
}

fn emit_collapsed(
    text: &mut String,
    shown: &mut Vec<LineRange>,
    truncated: &mut Vec<u32>,
    lines: &[impl AsRef<str>],
    start: u32,
    end: u32,
    max_cols: usize,
) {
    let first_end = start.saturating_add(ADDED_RUN_EDGE - 1).min(end);
    for n in start..=first_end {
        emit_line(text, shown, truncated, lines, n, max_cols);
    }
    let last_start = end.saturating_sub(ADDED_RUN_EDGE - 1);
    if last_start > first_end.saturating_add(1) {
        text.push_str("…\n");
    }
    let from = last_start.max(first_end.saturating_add(1));
    if from <= end {
        for n in from..=end {
            emit_line(text, shown, truncated, lines, n, max_cols);
        }
    }
}

fn emit_line(
    text: &mut String,
    shown: &mut Vec<LineRange>,
    truncated: &mut Vec<u32>,
    lines: &[impl AsRef<str>],
    n: u32,
    max_cols: usize,
) {
    let Some(line) = lines.get((n as usize).wrapping_sub(1)) else {
        return;
    };
    push_numbered(text, shown, truncated, n, line.as_ref(), max_cols);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Eol;
    use crate::LineRange;
    use crate::render::ReadHeader;
    use mc_core::Tag;

    fn header() -> ReadHeader<'static> {
        ReadHeader {
            path: "src/apply.rs",
            tag: Tag(0x9F3E),
            eol: Eol::Lf,
        }
    }

    fn file(n: u32) -> Vec<String> {
        (1..=n).map(|i| format!("L{i}")).collect()
    }

    #[test]
    fn short_addition_shows_context_and_every_new_line() {
        let lines = file(8);
        let out = render_preview(
            &header(),
            Some("ok"),
            &lines,
            &[PreviewEdit::Added { start: 4, end: 6 }],
            400,
        );
        assert_eq!(out.text, "[src/apply.rs#9F3E] ok\n3:L3\n4:L4\n5:L5\n6:L6\n7:L7\n");
        assert_eq!(out.shown, vec![LineRange { start: 3, end: 7 }]);
    }

    #[test]
    fn five_added_lines_stay_expanded() {
        let lines = file(10);
        let out = render_preview(&header(), None, &lines, &[PreviewEdit::Added { start: 3, end: 7 }], 80);
        assert!(!out.text.contains('…'));
        assert_eq!(out.shown, vec![LineRange { start: 2, end: 8 }]);
    }

    #[test]
    fn six_added_lines_collapse_to_the_edges() {
        let lines = file(20);
        let out = render_preview(
            &header(),
            Some("ok"),
            &lines,
            &[PreviewEdit::Added { start: 5, end: 16 }],
            80,
        );
        assert_eq!(
            out.text,
            "[src/apply.rs#9F3E] ok\n4:L4\n5:L5\n6:L6\n…\n15:L15\n16:L16\n17:L17\n"
        );
        assert_eq!(
            out.shown,
            vec![LineRange { start: 4, end: 6 }, LineRange { start: 15, end: 17 },]
        );
    }

    #[test]
    fn deletion_shows_the_surviving_neighbours_only() {
        let lines = file(6);
        let out = render_preview(&header(), None, &lines, &[PreviewEdit::Deleted { following: 3 }], 80);
        assert_eq!(out.text, "[src/apply.rs#9F3E]\n2:L2\n3:L3\n");

        let eof = render_preview(&header(), None, &lines, &[PreviewEdit::Deleted { following: 7 }], 80);
        assert_eq!(eof.text, "[src/apply.rs#9F3E]\n6:L6\n");

        let head = render_preview(&header(), None, &lines, &[PreviewEdit::Deleted { following: 1 }], 80);
        assert_eq!(head.text, "[src/apply.rs#9F3E]\n1:L1\n");
    }

    #[test]
    fn distant_hunks_get_a_gap_row() {
        let lines = file(20);
        let out = render_preview(
            &header(),
            None,
            &lines,
            &[
                PreviewEdit::Added { start: 2, end: 2 },
                PreviewEdit::Added { start: 18, end: 18 },
            ],
            80,
        );
        assert_eq!(
            out.text,
            "[src/apply.rs#9F3E]\n1:L1\n2:L2\n3:L3\n…\n17:L17\n18:L18\n19:L19\n"
        );
    }

    #[test]
    fn crlf_header_and_column_cap() {
        let lines = vec!["abcdef".to_owned()];
        let header = ReadHeader {
            path: "a.rs",
            tag: Tag(0x000A),
            eol: Eol::Crlf,
        };
        let out = render_preview(&header, None, &lines, &[PreviewEdit::Added { start: 1, end: 1 }], 3);
        assert_eq!(out.text, "[a.rs#000A crlf]\n1:abc…[+3 bytes; :raw]\n");
        assert_eq!(out.truncated, vec![1]);
        assert!(out.shown.is_empty());
    }

    #[test]
    fn empty_file_deletion_is_header_only() {
        let lines: [&str; 0] = [];
        let out = render_preview(&header(), None, &lines, &[PreviewEdit::Deleted { following: 1 }], 80);
        assert_eq!(out.text, "[src/apply.rs#9F3E]\n");
    }
}
