//! 1-based line indexing, line-content slicing, and tree-sitter span normalization.

use mc_core::LineNo;
use tree_sitter::Node;

/// Precomputed byte-offset index for 1-based lines in a UTF-8 string.
///
/// A trailing newline (`"a\n"`) does not create a trailing empty line; `"a\n\n"` has two lines.
#[derive(Clone, Debug)]
pub(crate) struct LineIndex<'a> {
    text: &'a str,
    /// `(start_byte, end_byte_without_eol)` per 1-based line (stored at `line - 1`).
    spans: Vec<(usize, usize)>,
}

impl<'a> LineIndex<'a> {
    pub fn new(text: &'a str) -> Self {
        let mut spans = Vec::new();
        if text.is_empty() {
            return Self { text, spans };
        }
        let bytes = text.as_bytes();
        let mut start = 0;
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'\n' {
                let end = if i > start && bytes[i - 1] == b'\r' { i - 1 } else { i };
                spans.push((start, end));
                start = i + 1;
            }
            i += 1;
        }
        if start < bytes.len() {
            let end = if bytes[bytes.len() - 1] == b'\r' {
                bytes.len() - 1
            } else {
                bytes.len()
            };
            spans.push((start, end));
        }
        Self { text, spans }
    }

    pub fn text(&self) -> &'a str {
        self.text
    }

    pub fn line_count(&self) -> u32 {
        self.spans.len() as u32
    }

    /// 0-based byte span `(start, end_without_eol)` for a 1-based `line`.
    pub fn line_span(&self, line: LineNo) -> Option<(usize, usize)> {
        if line == 0 {
            return None;
        }
        self.spans.get((line - 1) as usize).copied()
    }

    /// Line text without its trailing `\n` or `\r\n`.
    pub fn line_text(&self, line: LineNo) -> Option<&'a str> {
        let (s, e) = self.line_span(line)?;
        Some(&self.text[s..e])
    }

    /// Byte offset of the first non-whitespace character on `line`, or `None` if blank/out-of-bounds.
    pub fn first_non_ws_byte(&self, line: LineNo) -> Option<usize> {
        let (s, e) = self.line_span(line)?;
        let slice = &self.text[s..e];
        for (rel, ch) in slice.char_indices() {
            if !ch.is_whitespace() {
                return Some(s + rel);
            }
        }
        None
    }

    /// 1-based line containing `byte` (clamped to `1..=line_count`). Returns `0` for empty text.
    pub fn line_at_byte(&self, byte: usize) -> LineNo {
        if self.spans.is_empty() {
            return 0;
        }
        let idx = self.spans.partition_point(|&(s, _)| s <= byte);
        idx.max(1).min(self.spans.len()) as u32
    }

    /// 1-based start line of `node`.
    pub fn node_start_line(&self, node: Node<'_>) -> LineNo {
        self.line_at_byte(node.start_byte())
    }

    /// Effective 1-based last content line of `node`, trimming trailing whitespace/newlines
    /// that some grammars (Markdown sections, TOML tables, YAML mappings, line comments) consume.
    pub fn node_end_line(&self, node: Node<'_>) -> LineNo {
        let start = node.start_byte();
        let mut end = node.end_byte().min(self.text.len());
        let bytes = self.text.as_bytes();
        while end > start && matches!(bytes[end - 1], b'\n' | b'\r' | b' ' | b'\t') {
            end -= 1;
        }
        if end == start {
            self.line_at_byte(start)
        } else {
            self.line_at_byte(end - 1)
        }
    }

    /// Trimmed text of the node's opening line from `node.start_byte()` to end-of-line.
    pub fn node_opener_text(&self, node: Node<'_>) -> &'a str {
        let start_line = self.node_start_line(node);
        let Some((_, line_end)) = self.line_span(start_line) else {
            return "";
        };
        let s = node.start_byte().min(line_end);
        let e = node.end_byte().min(line_end);
        self.text[s..e].trim()
    }
}
