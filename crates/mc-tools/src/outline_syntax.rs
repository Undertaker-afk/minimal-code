//! [`OutlineSource`](crate::OutlineSource) backed by `mc-syntax`.

use std::fmt::Write as _;

use mc_syntax::{Lang, Outline, Symbol, find_symbols, has_parse_errors, outline, symbols};
use mc_text::{DEFAULT_MAX_COLS, LineRange, ReadHeader, format_header, format_read_row};

use crate::{OutlineRendered, OutlineRequest, OutlineSource};

/// Tree-sitter outlines and `:sym:` lookup for every language `mc-syntax` parses.
///
/// Unknown extensions return `None` so `read` keeps the numbered window. A symbol
/// query that matches nothing also returns `None`.
#[derive(Clone, Copy, Debug, Default)]
pub struct SyntaxOutline;

impl SyntaxOutline {
    pub fn new() -> Self {
        Self
    }
}

impl OutlineSource for SyntaxOutline {
    fn outline(&mut self, req: &OutlineRequest<'_>) -> Option<OutlineRendered> {
        let lang = Lang::from_path(req.path)?;
        let text = file_text(req.lines);
        symbols(&text, lang)?;
        let summary = outline(&text, lang);
        if summary.seen_lines.is_empty() && !req.lines.is_empty() && has_parse_errors(&text, lang) {
            return None;
        }
        Some(render_outline(req, &summary))
    }

    fn symbol(&mut self, req: &OutlineRequest<'_>, name: &str) -> Option<OutlineRendered> {
        let lang = Lang::from_path(req.path)?;
        let text = file_text(req.lines);
        let hits = find_symbols(&text, lang, name)?;
        if hits.is_empty() {
            return None;
        }
        Some(render_symbols(req, name, &hits))
    }
}

fn file_text(lines: &[String]) -> String {
    if lines.is_empty() {
        return String::new();
    }
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

fn render_outline(req: &OutlineRequest<'_>, summary: &Outline) -> OutlineRendered {
    let header = format_header(&read_header(req), Some("outline"));
    OutlineRendered {
        text: format!("{header}\n{}", summary.text),
        seen: merge_lines(&summary.seen_lines),
    }
}

fn render_symbols(req: &OutlineRequest<'_>, query: &str, hits: &[Symbol]) -> OutlineRendered {
    let header = format_header(&read_header(req), Some(&format!("sym {}", symbol_label(query, hits))));
    let ranges = merge_symbol_ranges(hits);
    let mut text = String::new();
    let _ = writeln!(text, "{header}");
    let mut seen = Vec::new();
    for (index, range) in ranges.iter().enumerate() {
        if index > 0 && range.start > ranges[index - 1].end.saturating_add(1) {
            text.push_str("…\n");
        }
        seen.extend(write_range(&mut text, req.lines, *range));
    }
    OutlineRendered { text, seen }
}

fn symbol_label(query: &str, hits: &[Symbol]) -> String {
    let first = &hits[0].qualified;
    if hits.iter().all(|hit| hit.qualified == *first) {
        first.clone()
    } else {
        query.trim().to_string()
    }
}

fn merge_symbol_ranges(hits: &[Symbol]) -> Vec<LineRange> {
    let mut ranges: Vec<LineRange> = hits.iter().map(|hit| hit.range).collect();
    ranges.sort_by_key(|range| (range.start, range.end));
    let mut merged: Vec<LineRange> = Vec::new();
    for range in ranges {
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

fn write_range(out: &mut String, lines: &[String], range: LineRange) -> Vec<(u32, u32)> {
    let mut seen = Vec::new();
    let mut open: Option<(u32, u32)> = None;
    let last = (lines.len() as u32).min(range.end);
    if range.start == 0 || range.start > last {
        return seen;
    }
    for line in range.start..=last {
        let row = lines.get((line - 1) as usize).map(String::as_str).unwrap_or("");
        let (rendered, cut) = format_read_row(line, row, DEFAULT_MAX_COLS);
        let _ = writeln!(out, "{rendered}");
        if cut {
            if let Some(span) = open.take() {
                seen.push(span);
            }
        } else if let Some((_, end)) = open.as_mut() {
            *end = line;
        } else {
            open = Some((line, line));
        }
    }
    if let Some(span) = open {
        seen.push(span);
    }
    seen
}

fn merge_lines(lines: &[u32]) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    let mut iter = lines.iter().copied();
    let Some(mut start) = iter.next() else {
        return out;
    };
    let mut end = start;
    for line in iter {
        if line == end.saturating_add(1) {
            end = line;
        } else {
            out.push((start, end));
            start = line;
            end = line;
        }
    }
    out.push((start, end));
    out
}

fn read_header<'a>(req: &'a OutlineRequest<'a>) -> ReadHeader<'a> {
    ReadHeader {
        path: req.path,
        tag: req.tag,
        eol: req.eol,
    }
}
