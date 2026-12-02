//! `read`, `search`, and `write` as plain functions over a shared [`ToolContext`].
//!
//! The agent crate owns the tool trait. This crate stays trait-agnostic: each function takes
//! JSON arguments and returns a [`ToolOutput`]. Snapshots and seen lines go into [`mc_store::Store`].
//! Structural outlines come from [`SyntaxOutline`] (`mc-syntax`). [`OutlineSource`] is the hook.

mod diagnostics;
mod dirlist;
mod messages;
mod outline_syntax;
mod read;
mod resolve;
mod run;
mod search;
mod selector;
mod write;

use mc_core::{PathKey, Tag};
use mc_fs::WorkspaceFs;
use mc_store::{CallId, Store};
use mc_text::Eol;

pub use diagnostics::anchor_diagnostics;
pub use outline_syntax::SyntaxOutline;
pub use read::read;
pub use run::{RunApproval, RunResolution, RunSandbox, RunTool, integrate_run_output, integrate_run_output_meta};
pub use search::search;
pub use write::{write, write_request_path};

/// Default numbered-read window (PLAN.md §7.1.1).
pub const READ_WINDOW: u32 = 300;

/// Directory listings show at most this many entries per directory.
pub const DIR_ENTRY_CAP: usize = 12;

/// Directory listings expand this many levels below the listed directory.
pub const DIR_DEPTH: usize = 2;

/// `:all` pages are this many rendered lines long.
pub const DIR_PAGE: usize = 300;

/// Code files at least this long ask [`OutlineSource`] before falling back to [`READ_WINDOW`].
pub const OUTLINE_MIN_LINES: usize = 100;

/// Shared handles for one session. `turn` is stored on read and search snapshots.
/// `call_id` is stored on writes ([`mc_store::Origin::OwnEdit`]). `outlines` is optional.
pub struct ToolContext {
    pub fs: WorkspaceFs,
    pub store: Store,
    pub turn: u32,
    pub call_id: u64,
    pub outlines: Option<Box<dyn OutlineSource>>,
}

impl ToolContext {
    pub fn new(fs: WorkspaceFs, store: Store) -> Self {
        Self {
            fs,
            store,
            turn: 0,
            call_id: 0,
            outlines: None,
        }
    }

    pub(crate) fn call_id(&self) -> CallId {
        CallId(self.call_id)
    }
}

/// Inclusive 1-based line span that was shown, and therefore marked seen.
pub type LineSpan = (u32, u32);

/// Line spans of one file that this call marked seen.
pub type SeenLines = Vec<LineSpan>;

/// One file version and the line spans this call marked seen.
pub type SeenRecord = (PathKey, Tag, SeenLines);

/// One tool result. `seen` is what this call marked editable: inclusive 1-based ranges,
/// excluding lines cut at the column cap.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolOutput {
    pub text: String,
    pub is_error: bool,
    pub seen: Vec<SeenRecord>,
}

impl ToolOutput {
    pub fn ok(text: impl Into<String>, seen: Vec<SeenRecord>) -> Self {
        Self {
            text: text.into(),
            is_error: false,
            seen,
        }
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            is_error: true,
            seen: Vec::new(),
        }
    }
}

/// A finished outline or symbol section. `text` replaces the numbered window.
/// `seen` lists lines that were actually shown; everything else stays unseen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineRendered {
    pub text: String,
    pub seen: Vec<(u32, u32)>,
}

/// File text offered to an outline provider (`mc-syntax` later).
#[derive(Clone, Debug)]
pub struct OutlineRequest<'a> {
    pub path: &'a str,
    pub tag: Tag,
    pub eol: Eol,
    pub lines: &'a [String],
    /// Set for `:outline` and `:sym`. Auto-summary of a long code file leaves this false.
    pub forced: bool,
}

/// Hook for structural summaries. Returning `None` keeps the numbered window
/// (`:sym` is an error instead — a symbol read must not dump the file).
pub trait OutlineSource: Send {
    fn outline(&mut self, req: &OutlineRequest<'_>) -> Option<OutlineRendered>;

    fn symbol(&mut self, req: &OutlineRequest<'_>, name: &str) -> Option<OutlineRendered> {
        let _ = (req, name);
        None
    }
}
