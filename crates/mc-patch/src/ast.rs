//! Patch AST (PLAN.md §8.2) plus parser event, warning and error types.

use std::fmt;

use mc_core::{ErrorKind, Tag};

/// Source location inside the accumulated patch input: byte offsets (end
/// exclusive, line terminator excluded) and 1-based line numbers (end
/// inclusive).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Span {
    pub start_byte: usize,
    pub end_byte: usize,
    pub start_line: u32,
    pub end_line: u32,
}

impl Span {
    pub fn point(byte: usize, line: u32) -> Self {
        Self {
            start_byte: byte,
            end_byte: byte,
            start_line: line,
            end_line: line,
        }
    }

    pub fn line(start_byte: usize, end_byte: usize, line: u32) -> Self {
        Self {
            start_byte,
            end_byte,
            start_line: line,
            end_line: line,
        }
    }

    pub fn join(self, other: Self) -> Self {
        Self {
            start_byte: self.start_byte.min(other.start_byte),
            end_byte: self.end_byte.max(other.end_byte),
            start_line: self.start_line.min(other.start_line),
            end_line: self.end_line.max(other.end_line),
        }
    }
}

/// 1-based line number in a file.
pub type LineNo = u32;

/// Closed line range in a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Range {
    pub start: LineNo,
    pub end: LineNo,
}

impl Range {
    pub fn new(start: LineNo, end: LineNo) -> Self {
        Self { start, end }
    }

    pub fn is_empty(self) -> bool {
        self.start > self.end
    }

    pub fn len(self) -> u32 {
        if self.is_empty() { 0 } else { self.end - self.start + 1 }
    }
}

impl fmt::Display for Range {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.={}", self.start, self.end)
    }
}

/// Single-char register name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Reg(pub char);

impl fmt::Display for Reg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, ":{}", self.0)
    }
}

/// Parsed op header line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpHeader {
    Put { range: Range, reg: Option<Reg> },
    Cut { range: Range },
    Move { src: Range, dst: LineNo },
    Replace,
    Eof,
}

/// A patch section header `[path]` or `[path#TAG]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatchSection {
    pub path: String,
    pub tag: Option<Tag>,
    pub span: Span,
}

/// A body row. In a PUT/REPLACE body only `Add` rows carry file content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BodyRow {
    Add(String),
    Del(String),
    Ctx(String),
}

impl BodyRow {
    pub fn text(&self) -> &str {
        match self {
            BodyRow::Add(s) | BodyRow::Del(s) | BodyRow::Ctx(s) => s,
        }
    }

    pub fn is_add(&self) -> bool {
        matches!(self, BodyRow::Add(_))
    }
}

/// Fully parsed op (AST form). The streaming parser emits events; this type is
/// used by [`crate::parse_patch`] and downstream consumers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    Put {
        range: Range,
        reg: Option<Reg>,
        rows: Vec<BodyRow>,
        span: Span,
    },
    Cut {
        range: Range,
        span: Span,
    },
    Move {
        src: Range,
        dst: LineNo,
        span: Span,
    },
    Replace {
        rows: Vec<BodyRow>,
        span: Span,
    },
    Eof {
        span: Span,
    },
}

/// Warning emitted for tolerated/recovered input. The patch may still be usable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Warning {
    pub message: String,
    pub span: Span,
}

impl Warning {
    pub fn new(message: impl Into<String>, span: Span) -> Self {
        Self {
            message: message.into(),
            span,
        }
    }
}

/// A parse error. The parser emits this as an event and can continue at the
/// next section boundary when the error is recoverable at section scope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    pub kind: ErrorKind,
    pub message: String,
    pub span: Span,
}

impl ParseError {
    pub fn new(kind: ErrorKind, message: impl Into<String>, span: Span) -> Self {
        Self {
            kind,
            message: message.into(),
            span,
        }
    }
}

/// Event emitted by the streaming parser (§8.6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PatchEvent {
    SectionStart {
        path: String,
        tag: Option<Tag>,
        span: Span,
    },
    OpStart {
        op_header: OpHeader,
        raw_header: String,
        span: Span,
    },
    BodyRow {
        row: BodyRow,
        span: Span,
    },
    /// The op is complete; `span` covers the op line through its last body row.
    OpEnd {
        span: Span,
    },
    Recovered {
        warning: Warning,
    },
    Error {
        error: ParseError,
    },
}
