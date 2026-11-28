//! Patch AST (PLAN.md §8.2) plus the parser's event, warning and error types (§8.6).

use std::fmt;

use mc_core::{ErrorKind, LineNo, Tag};

/// Location inside the patch input: byte offsets into the (decoded) patch text, end exclusive and line
/// terminator excluded, plus 1-based patch line numbers (end inclusive).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Span {
    pub start_byte: usize,
    pub end_byte: usize,
    pub start_line: u32,
    pub end_line: u32,
}

impl Span {
    /// Span of one patch line.
    pub fn line(start_byte: usize, end_byte: usize, line: u32) -> Self {
        Self {
            start_byte,
            end_byte,
            start_line: line,
            end_line: line,
        }
    }

    /// Smallest span covering both.
    pub fn join(self, other: Self) -> Self {
        Self {
            start_byte: self.start_byte.min(other.start_byte),
            end_byte: self.end_byte.max(other.end_byte),
            start_line: self.start_line.min(other.start_line),
            end_line: self.end_line.max(other.end_line),
        }
    }
}

/// A node plus where it was written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spanned<T> {
    pub node: T,
    pub span: Span,
}

/// Where an op applies. All numbers refer to the version named by the section tag (§7.3.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Loc {
    /// `N.=M`: original lines N..=M.
    Range(LineNo, LineNo),
    /// `<N`: the gap before line N (`<1` = file head).
    Before(LineNo),
    /// `>N`: the gap after line N.
    After(LineNo),
    /// `>$`: the gap after the last line.
    Eof,
    /// `N*`: the syntactic block opening at line N (M3).
    Block(LineNo),
    /// `>N*`: the gap after the block opening at line N (M3).
    AfterBlock(LineNo),
}

impl fmt::Display for Loc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Loc::Range(a, b) => write!(f, "{a}.={b}"),
            Loc::Before(n) => write!(f, "<{n}"),
            Loc::After(n) => write!(f, ">{n}"),
            Loc::Eof => f.write_str(">$"),
            Loc::Block(n) => write!(f, "{n}*"),
            Loc::AfterBlock(n) => write!(f, ">{n}*"),
        }
    }
}

/// A register (§3.3 rule 5). Named registers persist for the session; the anonymous one is call-local.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Reg {
    /// No `@name` given (paste only; a `CUT` without `@name` has `reg: None` and fills this register).
    Anon,
    /// `@name`, name matching `[A-Za-z0-9_-]+`.
    Named(String),
}

impl fmt::Display for Reg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Reg::Anon => Ok(()),
            Reg::Named(n) => write!(f, "@{n}"),
        }
    }
}

/// One edit operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    /// `PUT loc:` plus rows: replace a range/block, or insert into a gap. `body` holds the row texts without `+`.
    Put { loc: Loc, body: Vec<String> },
    /// `CUT N.=M` / `CUT N*`: delete, capturing into `reg` (or the anonymous register when `None`).
    Cut { loc: Loc, reg: Option<Reg> },
    /// `PUT <N @r`, `PUT >N`, `PUT N.=M @r`, `PUT N* @r`: paste a register into a gap or over a range/block.
    Paste { loc: Loc, reg: Reg },
    /// `REM`: delete the file.
    Rem,
    /// `MV DEST`: write the edited file to `dest` and delete the source.
    Mv { dest: String },
}

impl Op {
    /// The op's header line without its body.
    pub fn header(&self) -> OpHeader {
        match self {
            Op::Put { loc, .. } => OpHeader::Put { loc: *loc },
            Op::Cut { loc, reg } => OpHeader::Cut {
                loc: *loc,
                reg: reg.clone(),
            },
            Op::Paste { loc, reg } => OpHeader::Paste {
                loc: *loc,
                reg: reg.clone(),
            },
            Op::Rem => OpHeader::Rem,
            Op::Mv { dest } => OpHeader::Mv { dest: dest.clone() },
        }
    }

    /// The location the op addresses (`None` for whole-file ops).
    pub fn loc(&self) -> Option<Loc> {
        match self {
            Op::Put { loc, .. } | Op::Cut { loc, .. } | Op::Paste { loc, .. } => Some(*loc),
            Op::Rem | Op::Mv { .. } => None,
        }
    }
}

/// Displays the canonical header line (`PUT 3.=5:`, `CUT 9* @f`, …), as used in messages.
impl fmt::Display for Op {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.header().fmt(f)
    }
}

/// An op line as soon as it has been read (streamed before the body).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpHeader {
    Put { loc: Loc },
    Cut { loc: Loc, reg: Option<Reg> },
    Paste { loc: Loc, reg: Reg },
    Rem,
    Mv { dest: String },
}

/// Displays the canonical spelling of the op line.
impl fmt::Display for OpHeader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OpHeader::Put { loc } => write!(f, "PUT {loc}:"),
            OpHeader::Cut { loc, reg: None } => write!(f, "CUT {loc}"),
            OpHeader::Cut { loc, reg: Some(r) } => write!(f, "CUT {loc} {r}"),
            OpHeader::Paste { loc, reg: Reg::Anon } => write!(f, "PUT {loc}"),
            OpHeader::Paste { loc, reg } => write!(f, "PUT {loc} {reg}"),
            OpHeader::Rem => f.write_str("REM"),
            OpHeader::Mv { dest } => write!(f, "MV {dest}"),
        }
    }
}

/// The `#TAG` part of a section header.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum TagRef {
    /// 4 hex digits.
    Hex(Tag),
    /// `#NEW`: create the file (M3).
    New,
    /// `[path]` or `[path#]`.
    Missing,
    /// Anything else (`#TAG`, `#XXXX`, `#12345`): the engine answers `Error[missing_tag]`.
    Placeholder(String),
}

impl fmt::Display for TagRef {
    /// Formats the `#…` suffix of a canonical header (empty for `Missing`).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TagRef::Hex(t) => write!(f, "#{t}"),
            TagRef::New => f.write_str("#NEW"),
            TagRef::Missing => Ok(()),
            TagRef::Placeholder(s) => write!(f, "#{s}"),
        }
    }
}

/// One `[PATH#TAG]` section with its ops. Same-path sections are kept separate here; the engine merges them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub path: String,
    pub tag: TagRef,
    pub ops: Vec<Spanned<Op>>,
    pub warnings: Vec<Warning>,
    /// The header line.
    pub span: Span,
}

/// A fully parsed patch. Executable only when `errors` is empty.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Patch {
    pub sections: Vec<Section>,
    /// Recoveries outside any section (e.g. a stripped fence before the first header).
    pub warnings: Vec<Warning>,
    /// Every parse error, in input order (all are reported together, §7.3.3 rule 9).
    pub errors: Vec<ParseError>,
}

impl Patch {
    pub fn is_ok(&self) -> bool {
        self.errors.is_empty()
    }

    /// All warnings: patch-level first, then per section.
    pub fn all_warnings(&self) -> impl Iterator<Item = &Warning> {
        self.warnings
            .iter()
            .chain(self.sections.iter().flat_map(|s| s.warnings.iter()))
    }
}

/// Which recovery fired (counted in the token ledger, §7.3.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WarningKind {
    /// ```` ``` ```` fence stripped.
    Fence,
    /// An op line or header was spelled leniently and rewritten to its canonical form.
    Normalised,
    /// Body rows without `+` (or blank lines inside a body) were taken as rows.
    AutoPrefixed,
    /// Copied `…` elision rows were dropped.
    Elided,
    /// `PUT N.=M:` / `PUT N*:` without rows became a `CUT`.
    EmptyPut,
}

/// A recovery: the patch is still usable; the text is shown under `Warnings:`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Warning {
    pub kind: WarningKind,
    pub text: String,
    pub span: Span,
}

/// Which parse rejection this is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ParseErrorKind {
    /// Generic `expected PUT N.=M: · …` error.
    Unexpected,
    /// `-` or context rows in a body.
    DiffRows,
    /// A copied read row (`120:foo`) in a body.
    ReadRow,
}

/// A rejection. Its `message` is the byte-stable Appendix C text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    pub kind: ParseErrorKind,
    pub message: String,
    pub span: Span,
}

impl ParseError {
    /// Always [`ErrorKind::Parse`].
    pub fn error_kind(&self) -> ErrorKind {
        ErrorKind::Parse
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ParseError {}

/// Streaming parser event (§8.6). Events depend only on the input text, never on how it was chunked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PatchEvent {
    /// A valid `[PATH#TAG]` header.
    SectionStart {
        path: String,
        tag: TagRef,
        span: Span,
    },
    /// An op line was recognised; for a `PUT …:` its rows follow as `BodyRow`s.
    OpStart {
        op: OpHeader,
        span: Span,
    },
    /// One body row (text without `+`).
    BodyRow {
        text: String,
        span: Span,
    },
    /// The op is complete. `op` is final (an empty `PUT` arrives here as a `Cut`); `op.span` covers the op line
    /// through its last row.
    OpEnd {
        op: Spanned<Op>,
    },
    /// The current section ended (next header, `*** End Patch` or end of input).
    SectionEnd,
    Recovered {
        warning: Warning,
    },
    Error {
        error: ParseError,
    },
}
