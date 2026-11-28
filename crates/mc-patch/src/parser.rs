//! Line-oriented streaming LinePatch parser (§8.6).

use std::collections::VecDeque;

use mc_core::ErrorKind;

use crate::ast::{BodyRow, Op, OpHeader, ParseError, PatchEvent, PatchSection, Span, Warning};
use crate::messages;
use crate::opline::{HeaderParse, OpParse, parse_header, parse_op_line};

/// Streaming parser. Feed chunks, drain events, then call [`finish`](Self::finish).
#[derive(Debug, Default)]
pub struct LinePatchParser {
    buf: String,
    line_no: u32,
    byte_pos: usize,
    state: State,
    pending: VecDeque<PatchEvent>,
    finished: bool,
}

#[derive(Debug)]
enum State {
    /// Outside any section.
    BetweenSections,
    /// Inside `[path#tag]`, expecting ops.
    InSection { section: PatchSection },
    /// After an op header that takes a body (PUT/REPLACE).
    InBody {
        section: PatchSection,
        header: OpHeader,
        op_span: Span,
        raw_header: String,
        rows: Vec<BodyRow>,
        first_add: Option<String>,
        auto_prefixed: usize,
    },
    /// Unrecoverable error inside current section; skip until next section header.
    RecoverSection,
}

impl Default for State {
    fn default() -> Self {
        State::BetweenSections
    }
}

impl LinePatchParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed a chunk of patch text and return any events produced.
    pub fn feed(&mut self, chunk: &str) -> Vec<PatchEvent> {
        if self.finished {
            return Vec::new();
        }
        self.buf.push_str(chunk);
        self.drain_lines();
        self.take_pending()
    }

    /// Flush any remaining buffered line and finalize parsing.
    pub fn finish(&mut self) -> Vec<PatchEvent> {
        if self.finished {
            return self.take_pending();
        }
        self.finished = true;
        if !self.buf.is_empty() {
            let line = std::mem::take(&mut self.buf);
            self.handle_physical_line(line, false);
        }
        self.finalize_end();
        self.take_pending()
    }

    fn take_pending(&mut self) -> Vec<PatchEvent> {
        self.pending.drain(..).collect()
    }

    fn drain_lines(&mut self) {
        loop {
            let Some(nl_idx) = self.buf.find('\n') else { break };
            let mut line = self.buf[..nl_idx].to_string();
            let mut term_len = 1usize;
            if line.ends_with('\r') {
                line.pop();
                term_len = 2;
            }
            self.buf.drain(..=nl_idx);
            self.handle_physical_line_with_term(line, term_len);
        }
    }

    fn handle_physical_line(&mut self, text: String, had_nl: bool) {
        let term_len = if had_nl { 1 } else { 0 };
        self.handle_physical_line_with_term(text, term_len);
    }

    fn handle_physical_line_with_term(&mut self, text: String, term_len: usize) {
        let line_no = self.line_no + 1;
        let start = self.byte_pos;
        let end = start + text.len();
        self.line_no = line_no;
        self.byte_pos = end + term_len;
        let span = Span::line(start, end, line_no);
        self.handle_line(text, span);
    }

    fn handle_line(&mut self, text: String, span: Span) {
        if is_fence_line(&text) && !self.in_body_rows() {
            self.pending.push_back(PatchEvent::Recovered {
                warning: Warning::new(messages::FENCE_STRIPPED, span),
            });
            return;
        }
        let trimmed = text.trim();
        if trimmed == "*** Begin Patch" || trimmed == "*** End Patch" {
            return;
        }

        match &mut self.state {
            State::BetweenSections => self.handle_between_sections(text, span),
            State::InSection { .. } => self.handle_in_section(text, span),
            State::InBody { .. } => self.handle_in_body(text, span),
            State::RecoverSection => self.handle_recover_section(text, span),
        }
    }

    fn in_body_rows(&self) -> bool {
        matches!(self.state, State::InBody { .. })
    }

    fn handle_between_sections(&mut self, text: String, span: Span) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        match parse_header(trimmed) {
            HeaderParse::Ok { path, tag, .. } => {
                let section = PatchSection {
                    path: path.clone(),
                    tag,
                    span,
                };
                self.pending.push_back(PatchEvent::SectionStart { path, tag, span });
                self.state = State::InSection { section };
            }
            HeaderParse::Malformed { message } => {
                self.pending.push_back(PatchEvent::Error {
                    error: ParseError::new(ErrorKind::Parse, message, span),
                });
            }
            HeaderParse::NotHeader => {
                if is_body_row(&text) {
                    self.pending.push_back(PatchEvent::Error {
                        error: ParseError::new(ErrorKind::Parse, messages::MISSING_PUT_HEADER.to_string(), span),
                    });
                }
                // else ignore loose text between sections
            }
        }
    }

    fn handle_in_section(&mut self, text: String, span: Span) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        match parse_header(trimmed) {
            HeaderParse::Ok { path, tag, .. } => {
                self.pending.push_back(PatchEvent::Recovered {
                    warning: Warning::new(messages::UNCLOSED_SECTION, span),
                });
                let section = PatchSection {
                    path: path.clone(),
                    tag,
                    span,
                };
                self.pending.push_back(PatchEvent::SectionStart { path, tag, span });
                self.state = State::InSection { section };
                return;
            }
            HeaderParse::Malformed { message } => {
                self.pending.push_back(PatchEvent::Error {
                    error: ParseError::new(ErrorKind::Parse, message, span),
                });
                return;
            }
            HeaderParse::NotHeader => {}
        }

        match parse_op_line(trimmed) {
            OpParse::Ok { header, canonical } => {
                self.emit_normalization_if_needed(trimmed, &canonical, span);
                self.start_op(header, trimmed.to_string(), span);
            }
            OpParse::Malformed { message } => {
                self.pending.push_back(PatchEvent::Error {
                    error: ParseError::new(ErrorKind::Parse, message, span),
                });
            }
            OpParse::NotOp => {
                if is_body_row(&text) {
                    self.pending.push_back(PatchEvent::Error {
                        error: ParseError::new(ErrorKind::Parse, messages::MISSING_PUT_HEADER.to_string(), span),
                    });
                } else {
                    self.pending.push_back(PatchEvent::Error {
                        error: ParseError::new(ErrorKind::Parse, messages::BAD_OP.to_string(), span),
                    });
                }
            }
        }
    }

    fn start_op(&mut self, header: OpHeader, raw_header: String, span: Span) {
        let section = match &self.state {
            State::InSection { section } => section.clone(),
            _ => return,
        };
        match header {
            OpHeader::Put { .. } | OpHeader::Replace => {
                self.pending.push_back(PatchEvent::OpStart {
                    op_header: header.clone(),
                    raw_header: raw_header.clone(),
                    span,
                });
                self.state = State::InBody {
                    section,
                    header,
                    op_span: span,
                    raw_header,
                    rows: Vec::new(),
                    first_add: None,
                    auto_prefixed: 0,
                };
            }
            OpHeader::Cut { .. } | OpHeader::Move { .. } | OpHeader::Eof => {
                self.pending.push_back(PatchEvent::OpStart {
                    op_header: header.clone(),
                    raw_header,
                    span,
                });
                self.pending.push_back(PatchEvent::OpEnd { span });
                self.state = State::InSection { section };
            }
        }
    }

    fn handle_in_body(&mut self, text: String, span: Span) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            // blank lines inside body are ignored; they are not valid + rows but often appear between ops.
            return;
        }

        match parse_header(trimmed) {
            HeaderParse::Ok { path, tag, .. } => {
                self.finish_body();
                let section = PatchSection {
                    path: path.clone(),
                    tag,
                    span,
                };
                self.pending.push_back(PatchEvent::SectionStart { path, tag, span });
                self.state = State::InSection { section };
                return;
            }
            HeaderParse::Malformed { message } => {
                self.pending.push_back(PatchEvent::Error {
                    error: ParseError::new(ErrorKind::Parse, message, span),
                });
                return;
            }
            HeaderParse::NotHeader => {}
        }

        match parse_op_line(trimmed) {
            OpParse::Ok { header, canonical } => {
                self.finish_body();
                self.emit_normalization_if_needed(trimmed, &canonical, span);
                self.start_op(header, trimmed.to_string(), span);
                return;
            }
            OpParse::Malformed { message } => {
                self.finish_body();
                self.pending.push_back(PatchEvent::Error {
                    error: ParseError::new(ErrorKind::Parse, message, span),
                });
                self.state = State::RecoverSection;
                return;
            }
            OpParse::NotOp => {}
        }

        if let Some(row) = parse_body_row(&text) {
            match &row {
                BodyRow::Del(_) | BodyRow::Ctx(_) => {
                    self.pending.push_back(PatchEvent::Error {
                        error: ParseError::new(ErrorKind::Parse, messages::DIFF_ROWS.to_string(), span),
                    });
                    return;
                }
                BodyRow::Add(_) => {}
            }
            self.push_body_row(row, span);
            return;
        }

        if is_read_row(&text) {
            self.pending.push_back(PatchEvent::Error {
                error: ParseError::new(ErrorKind::Parse, messages::READ_ROW.to_string(), span),
            });
            return;
        }
        if is_elision_row(trimmed) {
            self.pending.push_back(PatchEvent::Recovered {
                warning: Warning::new(messages::ELISION_ROW, span),
            });
            return;
        }
        if is_fence_line(&text) {
            self.pending.push_back(PatchEvent::Recovered {
                warning: Warning::new(messages::FENCE_STRIPPED, span),
            });
            return;
        }

        // §7.3.4: auto-prefix plain content rows with +.
        if let State::InBody { auto_prefixed, .. } = &mut self.state {
            *auto_prefixed += 1;
        }
        self.push_body_row(BodyRow::Add(text.clone()), span);
    }

    fn push_body_row(&mut self, row: BodyRow, span: Span) {
        if let State::InBody { rows, first_add, .. } = &mut self.state {
            if first_add.is_none() {
                if let BodyRow::Add(s) = &row {
                    *first_add = Some(s.clone());
                }
            }
            rows.push(row.clone());
            self.pending.push_back(PatchEvent::BodyRow { row, span });
        }
    }

    fn finish_body(&mut self) {
        let (section, header, op_span, rows, auto_prefixed) =
            match std::mem::replace(&mut self.state, State::BetweenSections) {
                State::InBody {
                    section,
                    header,
                    op_span,
                    rows,
                    auto_prefixed,
                    ..
                } => (section, header, op_span, rows, auto_prefixed),
                other => {
                    self.state = other;
                    return;
                }
            };

        if auto_prefixed > 0 {
            self.pending.push_back(PatchEvent::Recovered {
                warning: Warning::new(messages::auto_prefixed(auto_prefixed), op_span),
            });
        }
        if let OpHeader::Put { range, reg: None } = &header {
            if rows.is_empty() {
                let loc = format!("{}.={}", range.start, range.end);
                self.pending.push_back(PatchEvent::Recovered {
                    warning: Warning::new(messages::empty_put_as_cut(&loc), op_span),
                });
                self.pending.push_back(PatchEvent::OpEnd { span: op_span });
                self.state = State::InSection { section };
                return;
            }
        }
        self.pending.push_back(PatchEvent::OpEnd { span: op_span });
        self.state = State::InSection { section };
    }

    fn handle_recover_section(&mut self, text: String, span: Span) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        if let HeaderParse::Ok { path, tag, .. } = parse_header(trimmed) {
            let section = PatchSection {
                path: path.clone(),
                tag,
                span,
            };
            self.pending.push_back(PatchEvent::SectionStart { path, tag, span });
            self.state = State::InSection { section };
        }
    }

    fn finalize_end(&mut self) {
        match std::mem::replace(&mut self.state, State::BetweenSections) {
            State::InBody {
                section,
                header,
                op_span,
                raw_header,
                rows,
                first_add,
                auto_prefixed,
            } => {
                self.state = State::InBody {
                    section,
                    header,
                    op_span,
                    raw_header,
                    rows,
                    first_add,
                    auto_prefixed,
                };
                self.finish_body();
            }
            State::InSection { .. } | State::RecoverSection | State::BetweenSections => {
                self.state = State::BetweenSections;
            }
        }
    }

    fn emit_normalization_if_needed(&mut self, raw: &str, canonical: &str, span: Span) {
        let raw_norm = raw.trim();
        if raw_norm != canonical {
            self.pending.push_back(PatchEvent::Recovered {
                warning: Warning::new(messages::normalised(raw_norm, canonical), span),
            });
        }
    }
}

fn is_fence_line(text: &str) -> bool {
    text.trim().starts_with("```")
}

fn is_body_row(text: &str) -> bool {
    matches!(text.as_bytes().first(), Some(b'+') | Some(b'-') | Some(b' '))
}

fn parse_body_row(text: &str) -> Option<BodyRow> {
    let mut chars = text.chars();
    let prefix = chars.next()?;
    let rest = chars.as_str().to_string();
    match prefix {
        '+' => Some(BodyRow::Add(rest)),
        '-' => Some(BodyRow::Del(rest)),
        ' ' => Some(BodyRow::Ctx(rest)),
        _ => None,
    }
}

fn is_read_row(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == 0 || i >= bytes.len() {
        return false;
    }
    bytes[i] == b':'
}

fn is_elision_row(trimmed: &str) -> bool {
    trimmed == "\u{2026}" || trimmed == "..."
}

/// Parse a complete patch into sections. Convenience wrapper over the streaming parser.
pub fn parse_patch(input: &str) -> (Vec<PatchSectionOps>, Vec<PatchEvent>) {
    let mut parser = LinePatchParser::new();
    let mut events = Vec::new();
    events.extend(parser.feed(input));
    events.extend(parser.finish());
    let sections = collect_sections(&events);
    (sections, events)
}

/// Section with parsed ops, collected from events.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatchSectionOps {
    pub section: PatchSection,
    pub ops: Vec<Op>,
}

fn collect_sections(events: &[PatchEvent]) -> Vec<PatchSectionOps> {
    let mut out: Vec<PatchSectionOps> = Vec::new();
    let mut current: Option<PatchSectionOps> = None;
    let mut cur_header: Option<(OpHeader, Span)> = None;
    let mut cur_rows: Vec<BodyRow> = Vec::new();

    for ev in events {
        match ev {
            PatchEvent::SectionStart { path, tag, span } => {
                flush_op(&mut current, &mut cur_header, &mut cur_rows);
                if let Some(s) = current.take() {
                    out.push(s);
                }
                current = Some(PatchSectionOps {
                    section: PatchSection {
                        path: path.clone(),
                        tag: *tag,
                        span: *span,
                    },
                    ops: Vec::new(),
                });
            }
            PatchEvent::OpStart { op_header, span, .. } => {
                flush_op(&mut current, &mut cur_header, &mut cur_rows);
                cur_header = Some((op_header.clone(), *span));
                cur_rows.clear();
            }
            PatchEvent::BodyRow { row, .. } => {
                cur_rows.push(row.clone());
            }
            PatchEvent::OpEnd { span } => {
                if let Some((header, start)) = cur_header.take() {
                    let op_span = start.join(*span);
                    if let Some(op) = build_op(header, cur_rows.clone(), op_span) {
                        if let Some(sec) = current.as_mut() {
                            sec.ops.push(op);
                        }
                    }
                    cur_rows.clear();
                }
            }
            PatchEvent::Recovered { .. } | PatchEvent::Error { .. } => {}
        }
    }
    flush_op(&mut current, &mut cur_header, &mut cur_rows);
    if let Some(s) = current.take() {
        out.push(s);
    }
    out
}

fn flush_op(
    current: &mut Option<PatchSectionOps>,
    cur_header: &mut Option<(OpHeader, Span)>,
    cur_rows: &mut Vec<BodyRow>,
) {
    if let Some((header, span)) = cur_header.take() {
        if let Some(op) = build_op(header, cur_rows.clone(), span) {
            if let Some(sec) = current.as_mut() {
                sec.ops.push(op);
            }
        }
        cur_rows.clear();
    }
}

fn build_op(header: OpHeader, rows: Vec<BodyRow>, span: Span) -> Option<Op> {
    match header {
        OpHeader::Put { range, reg } => {
            if rows.is_empty() && reg.is_none() {
                Some(Op::Cut { range, span })
            } else {
                Some(Op::Put { range, reg, rows, span })
            }
        }
        OpHeader::Cut { range } => Some(Op::Cut { range, span }),
        OpHeader::Move { src, dst } => Some(Op::Move { src, dst, span }),
        OpHeader::Replace => Some(Op::Replace { rows, span }),
        OpHeader::Eof => Some(Op::Eof { span }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::OpHeader;

    #[test]
    fn parse_simple_put() {
        let input = "[src/lib.rs#7C1E]\nPUT 1.=1:\n+hello\n";
        let (sections, events) = parse_patch(input);
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].ops.len(), 1);
        assert!(events.iter().any(|e| matches!(
            e,
            PatchEvent::OpStart {
                op_header: OpHeader::Put { .. },
                ..
            }
        )));
    }

    #[test]
    fn parse_multiple_sections() {
        let input = "[a.rs#1111]\nCUT 1.=1\n[b.rs#2222]\nCUT 2.=2\n";
        let (sections, _) = parse_patch(input);
        assert_eq!(sections.len(), 2);
    }
}
