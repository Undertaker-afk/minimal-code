//! Incremental, line-oriented LinePatch parser (§8.6) and the event → AST builder.
//!
//! The parser only acts on complete lines (the trailing partial line waits for more input or `finish()`), and
//! every bit of lookahead it keeps (held blank lines, a colon-less `PUT <N`) is line-based. The event stream is
//! therefore a pure function of the input text, independent of chunk boundaries.

use std::mem;

use crate::ast::{
    Loc, Op, OpHeader, ParseError, ParseErrorKind, Patch, PatchEvent, Reg, Section, Span, Spanned, Warning, WarningKind,
};
use crate::line::{BareKind, Class, OpLine, bare_kind, classify, parse_header};
use crate::messages;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum St {
    /// No section open yet (start of input or of an envelope).
    Top,
    /// Inside a valid section, expecting an op.
    Section,
    /// Inside a `PUT …:` body.
    Body,
    /// After a rejected op or stray row: swallow rows until the next op/header.
    Skip,
    /// After an invalid header or content before the first header: swallow until the next header.
    SkipSection,
    /// After `*** End Patch`.
    Ended,
    /// After junk following `*** End Patch`: ignore everything.
    Done,
}

#[derive(Debug)]
struct OpBuild {
    loc: Loc,
    text: String,
    line: u32,
    head_span: Span,
    span: Span,
    body: Vec<String>,
    auto: usize,
    elided: usize,
    rejected: usize,
    diff_reported: bool,
    read_reported: bool,
}

#[derive(Debug)]
struct Pending {
    loc: Loc,
    text: String,
    line: u32,
    span: Span,
}

#[derive(Debug)]
struct SectionInfo {
    ops: usize,
    errors: usize,
}

/// Streaming LinePatch parser. Feed it text in any chunks, then call [`Parser::finish`].
#[derive(Debug)]
pub struct Parser {
    buf: String,
    /// Bytes of `buf` already scanned for `\n`.
    scanned: usize,
    /// Byte offset of `buf[0]` in the whole input.
    offset: usize,
    line_no: u32,
    out: Vec<PatchEvent>,
    st: St,
    fence_open: bool,
    begun: bool,
    any_section: bool,
    any_error: bool,
    section: Option<SectionInfo>,
    op: Option<OpBuild>,
    pending: Option<Pending>,
    blanks: Vec<(String, Span)>,
    finished: bool,
}

impl Default for Parser {
    fn default() -> Self {
        Self::new()
    }
}

impl Parser {
    pub fn new() -> Self {
        Self {
            buf: String::new(),
            scanned: 0,
            offset: 0,
            line_no: 0,
            out: Vec::new(),
            st: St::Top,
            fence_open: false,
            begun: false,
            any_section: false,
            any_error: false,
            section: None,
            op: None,
            pending: None,
            blanks: Vec::new(),
            finished: false,
        }
    }

    /// Feed the next chunk; returns the events completed by it. Ignored after [`Parser::finish`].
    pub fn feed(&mut self, chunk: &str) -> impl Iterator<Item = PatchEvent> + '_ {
        if !self.finished {
            self.buf.push_str(chunk);
            let buf = mem::take(&mut self.buf);
            let mut start = 0;
            let mut from = self.scanned;
            while let Some(i) = buf[from..].find('\n') {
                let end = from + i;
                self.line(&buf[start..end], self.offset + start);
                start = end + 1;
                from = start;
            }
            self.buf = buf;
            self.buf.drain(..start);
            self.offset += start;
            self.scanned = self.buf.len();
        }
        self.out.drain(..)
    }

    /// End of input: flushes the last partial line and closes open ops/sections.
    pub fn finish(&mut self) -> impl Iterator<Item = PatchEvent> + '_ {
        if !self.finished {
            self.finished = true;
            if !self.buf.is_empty() {
                let last = mem::take(&mut self.buf);
                self.line(&last, self.offset);
                self.offset += last.len();
            }
            self.resolve_pending(false);
            self.end_op();
            let k = self.line_no + 1;
            self.end_section(k, "", self.eof_span());
            if !self.any_section && !self.any_error {
                self.error(ParseErrorKind::Unexpected, messages::parse(k, ""), self.eof_span());
            }
        }
        self.out.drain(..)
    }

    fn eof_span(&self) -> Span {
        let end = self.offset + self.buf.len();
        Span::line(end, end, self.line_no + 1)
    }

    fn line(&mut self, raw: &str, start: usize) {
        self.line_no += 1;
        let k = self.line_no;
        let text = raw.strip_suffix('\r').unwrap_or(raw);
        let span = Span::line(start, start + text.len(), k);
        if self.st == St::Done {
            return;
        }
        let mut class = classify(text);
        if matches!(class, Class::Blank) {
            if self.op.is_some() || self.pending.is_some() {
                self.blanks.push((text.to_string(), span));
            }
            return;
        }
        if self.pending.is_some() {
            let rows_follow = matches!(class, Class::Row(_));
            self.resolve_pending(rows_follow);
        }
        if let Class::Fence { bare } = class {
            if self.fence_open && bare {
                self.end_op();
                self.fence_open = false;
                return;
            }
            if self.fence_open || self.st == St::Body {
                class = Class::Bare(text);
            } else {
                self.end_op();
                self.fence_open = true;
                self.warn(WarningKind::Fence, messages::FENCE_STRIPPED.to_string(), span);
                return;
            }
        }
        if self.st == St::Body {
            match class {
                Class::Row(r) => {
                    self.flush_blanks();
                    self.push_row(r.to_string(), span);
                    return;
                }
                Class::Bare(b) => {
                    self.body_bare(b, k, span);
                    return;
                }
                _ => self.end_op(),
            }
        }
        self.expect(class, text, k, span);
    }

    /// Handling outside a body.
    fn expect(&mut self, class: Class<'_>, text: &str, k: u32, span: Span) {
        match class {
            Class::Blank | Class::Fence { .. } => {}
            Class::Header(t) => {
                if self.st == St::Ended {
                    return self.junk(k, text, span);
                }
                self.end_section(k, text, span);
                match parse_header(t) {
                    Some(h) => {
                        self.any_section = true;
                        self.section = Some(SectionInfo { ops: 0, errors: 0 });
                        self.st = St::Section;
                        self.out.push(PatchEvent::SectionStart {
                            path: h.path,
                            tag: h.tag,
                            span,
                        });
                        if h.canonical != t {
                            self.warn(WarningKind::Normalised, messages::normalised(t, &h.canonical), span);
                        }
                    }
                    None => {
                        self.unexpected(k, text, span);
                        self.st = St::SkipSection;
                    }
                }
            }
            Class::Op(op) => match self.st {
                St::Top => {
                    self.unexpected(k, text, span);
                    self.st = St::SkipSection;
                }
                St::SkipSection | St::Done => {}
                St::Ended => self.junk(k, text, span),
                St::Section | St::Skip | St::Body => self.start_op(op, text, k, span),
            },
            Class::Row(_) | Class::Bare(_) => match self.st {
                St::Top | St::Section => {
                    match class {
                        Class::Bare(b) => match bare_kind(b) {
                            BareKind::Diff => self.error(ParseErrorKind::DiffRows, messages::parse_diff_rows(k), span),
                            BareKind::ReadRow(n) => {
                                self.error(ParseErrorKind::ReadRow, messages::parse_read_row(k, n), span)
                            }
                            _ => self.unexpected(k, text, span),
                        },
                        _ => self.unexpected(k, text, span),
                    }
                    self.st = if self.st == St::Top { St::SkipSection } else { St::Skip };
                }
                St::Ended => self.junk(k, text, span),
                St::Skip | St::SkipSection | St::Body | St::Done => {}
            },
            Class::Begin => match self.st {
                St::Top if !self.begun => self.begun = true,
                St::Ended => {
                    self.begun = true;
                    self.st = St::Top;
                }
                _ => self.unexpected(k, text, span),
            },
            Class::End => match self.st {
                St::Ended => self.junk(k, text, span),
                _ => {
                    self.end_section(k, text, span);
                    self.begun = false;
                    self.st = St::Ended;
                }
            },
        }
    }

    fn start_op(&mut self, op: OpLine, text: &str, k: u32, span: Span) {
        let got = text.trim_end();
        match op {
            OpLine::Invalid => {
                self.unexpected(k, text, span);
                self.st = St::Skip;
            }
            OpLine::Body(loc) => self.open_body(loc, got, k, span),
            OpLine::Done(header) => {
                self.st = St::Section;
                self.emit_done(header, got, span);
            }
            OpLine::Pending(loc) => {
                self.st = St::Section;
                self.pending = Some(Pending {
                    loc,
                    text: got.to_string(),
                    line: k,
                    span,
                });
            }
        }
    }

    fn open_body(&mut self, loc: Loc, got: &str, k: u32, span: Span) {
        let header = OpHeader::Put { loc };
        let canonical = header.to_string();
        self.out.push(PatchEvent::OpStart { op: header, span });
        if canonical != got {
            self.warn(WarningKind::Normalised, messages::normalised(got, &canonical), span);
        }
        self.st = St::Body;
        self.op = Some(OpBuild {
            loc,
            text: got.to_string(),
            line: k,
            head_span: span,
            span,
            body: Vec::new(),
            auto: 0,
            elided: 0,
            rejected: 0,
            diff_reported: false,
            read_reported: false,
        });
    }

    fn emit_done(&mut self, header: OpHeader, got: &str, span: Span) {
        let canonical = header.to_string();
        self.out.push(PatchEvent::OpStart {
            op: header.clone(),
            span,
        });
        if canonical != got {
            self.warn(WarningKind::Normalised, messages::normalised(got, &canonical), span);
        }
        let node = match header {
            OpHeader::Put { loc } => Op::Put { loc, body: Vec::new() },
            OpHeader::Cut { loc, reg } => Op::Cut { loc, reg },
            OpHeader::Paste { loc, reg } => Op::Paste { loc, reg },
            OpHeader::Rem => Op::Rem,
            OpHeader::Mv { dest } => Op::Mv { dest },
        };
        self.push_op(Spanned { node, span });
    }

    /// Decide a colon-less `PUT loc`: rows follow → `PUT loc:`; otherwise a paste of the anonymous register
    /// (gaps only).
    fn resolve_pending(&mut self, rows_follow: bool) {
        let Some(p) = self.pending.take() else { return };
        if rows_follow {
            self.open_body(p.loc, &p.text, p.line, p.span);
            return;
        }
        self.blanks.clear();
        match p.loc {
            Loc::Before(_) | Loc::After(_) | Loc::Eof => self.emit_done(
                OpHeader::Paste {
                    loc: p.loc,
                    reg: Reg::Anon,
                },
                &p.text,
                p.span,
            ),
            _ => self.unexpected(p.line, &p.text, p.span),
        }
    }

    fn body_bare(&mut self, b: &str, k: u32, span: Span) {
        self.flush_blanks();
        let kind = bare_kind(b);
        let Some(op) = self.op.as_mut() else { return };
        match kind {
            BareKind::Diff => {
                op.rejected += 1;
                if !mem::replace(&mut op.diff_reported, true) {
                    self.error(ParseErrorKind::DiffRows, messages::parse_diff_rows(k), span);
                }
            }
            BareKind::ReadRow(n) => {
                op.rejected += 1;
                if !mem::replace(&mut op.read_reported, true) {
                    self.error(ParseErrorKind::ReadRow, messages::parse_read_row(k, n), span);
                }
            }
            BareKind::Elision => {
                op.elided += 1;
                op.span = op.span.join(span);
            }
            BareKind::Text => {
                op.auto += 1;
                self.push_row(b.to_string(), span);
            }
        }
    }

    /// Blank lines followed by more rows of the same body are blank rows.
    fn flush_blanks(&mut self) {
        let blanks = mem::take(&mut self.blanks);
        for (text, span) in blanks {
            if let Some(op) = self.op.as_mut() {
                op.auto += 1;
            }
            self.push_row(text, span);
        }
    }

    fn push_row(&mut self, text: String, span: Span) {
        if let Some(op) = self.op.as_mut() {
            op.body.push(text.clone());
            op.span = op.span.join(span);
        }
        self.out.push(PatchEvent::BodyRow { text, span });
    }

    fn end_op(&mut self) {
        self.blanks.clear();
        let Some(op) = self.op.take() else { return };
        if self.st == St::Body {
            self.st = St::Section;
        }
        if op.auto > 0 {
            self.warn(WarningKind::AutoPrefixed, messages::auto_prefixed(op.auto), op.span);
        }
        if op.elided > 0 {
            self.warn(WarningKind::Elided, messages::elided(op.elided), op.span);
        }
        let node = if op.body.is_empty() && op.rejected == 0 {
            match op.loc {
                Loc::Range(..) | Loc::Block(_) if op.elided == 0 => {
                    self.warn(
                        WarningKind::EmptyPut,
                        messages::empty_put(&op.loc.to_string()),
                        op.head_span,
                    );
                    Op::Cut { loc: op.loc, reg: None }
                }
                _ => return self.unexpected(op.line, &op.text, op.head_span),
            }
        } else {
            Op::Put {
                loc: op.loc,
                body: op.body,
            }
        };
        self.push_op(Spanned { node, span: op.span });
    }

    fn push_op(&mut self, op: Spanned<Op>) {
        if let Some(s) = self.section.as_mut() {
            s.ops += 1;
        }
        self.out.push(PatchEvent::OpEnd { op });
    }

    /// Close the open section; `section := header op+`, so an op-less one is an error at the line that ended it.
    fn end_section(&mut self, k: u32, got: &str, span: Span) {
        if let Some(s) = self.section.take() {
            if s.ops == 0 && s.errors == 0 {
                self.unexpected(k, got, span);
            }
            self.out.push(PatchEvent::SectionEnd);
        }
    }

    fn junk(&mut self, k: u32, text: &str, span: Span) {
        self.unexpected(k, text, span);
        self.st = St::Done;
    }

    fn unexpected(&mut self, k: u32, got: &str, span: Span) {
        self.error(ParseErrorKind::Unexpected, messages::parse(k, got.trim_end()), span);
    }

    fn error(&mut self, kind: ParseErrorKind, message: String, span: Span) {
        self.any_error = true;
        if let Some(s) = self.section.as_mut() {
            s.errors += 1;
        }
        self.out.push(PatchEvent::Error {
            error: ParseError { kind, message, span },
        });
    }

    fn warn(&mut self, kind: WarningKind, text: String, span: Span) {
        self.out.push(PatchEvent::Recovered {
            warning: Warning { kind, text, span },
        });
    }
}

/// Builds a [`Patch`] from an event stream (what [`parse`] does after a one-shot feed).
#[derive(Debug, Default)]
pub struct PatchBuilder {
    patch: Patch,
    open: bool,
}

impl PatchBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, ev: PatchEvent) {
        match ev {
            PatchEvent::SectionStart { path, tag, span } => {
                self.patch.sections.push(Section {
                    path,
                    tag,
                    ops: Vec::new(),
                    warnings: Vec::new(),
                    span,
                });
                self.open = true;
            }
            PatchEvent::SectionEnd => self.open = false,
            PatchEvent::OpStart { .. } | PatchEvent::BodyRow { .. } => {}
            PatchEvent::OpEnd { op } => {
                if let Some(s) = self.patch.sections.last_mut().filter(|_| self.open) {
                    s.ops.push(op);
                }
            }
            PatchEvent::Recovered { warning } => match self.patch.sections.last_mut().filter(|_| self.open) {
                Some(s) => s.warnings.push(warning),
                None => self.patch.warnings.push(warning),
            },
            PatchEvent::Error { error } => self.patch.errors.push(error),
        }
    }

    pub fn finish(self) -> Patch {
        self.patch
    }
}

impl Extend<PatchEvent> for PatchBuilder {
    fn extend<I: IntoIterator<Item = PatchEvent>>(&mut self, iter: I) {
        for ev in iter {
            self.push(ev);
        }
    }
}

/// One-shot event stream for a complete patch text.
pub fn parse_events(input: &str) -> Vec<PatchEvent> {
    let mut p = Parser::new();
    let mut events: Vec<PatchEvent> = p.feed(input).collect();
    events.extend(p.finish());
    events
}

/// Parse a complete patch text.
pub fn parse(input: &str) -> Patch {
    let mut b = PatchBuilder::new();
    b.extend(parse_events(input));
    b.finish()
}
