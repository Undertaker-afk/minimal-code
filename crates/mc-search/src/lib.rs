//! Search over ripgrep crates with edit-ready anchored output (PLAN.md §7.2).

mod engine;
mod opts;
mod path_spec;
mod tree;

use std::fmt;
use std::path::Path;

use mc_core::{LineNo, PathKey, Tag};
use xxhash_rust::xxh3::xxh3_64;

pub use crate::opts::SearchOpts;

/// Input query for [`search`] and [`search_with_tags`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchRequest {
    /// Rust regex pattern (treated as literal when `opts` includes `F`).
    pub pattern: String,
    /// File, directory, glob, `;`-separated list, or `!glob` exclusions (default: workspace root).
    pub path: Option<String>,
    /// Comma-separated options: `i`, `F`, `w`, `ctx=N`, `files`, `skip=N`, `max=N`, `multiline`.
    pub opts: String,
}

impl SearchRequest {
    /// Construct a search request with default `path` (workspace root) and empty `opts`.
    pub fn new(pattern: impl Into<String>) -> Self {
        Self {
            pattern: pattern.into(),
            path: None,
            opts: String::new(),
        }
    }
}

/// Result of executing a search query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchResult {
    /// Formatted edit-ready output text (or zero-match notice).
    pub output: String,
    /// Per-file structured hit data in display order.
    pub files: Vec<FileHits>,
    /// Total number of displayed matches across all files on this page.
    pub displayed_matches: usize,
    /// Number of non-binary files searched.
    pub searched_files: usize,
    /// Number of binary (or non-UTF-8) files skipped.
    pub skipped_binary: usize,
    /// `Some(next_skip)` when pagination truncated further results.
    pub next_skip: Option<usize>,
}

/// Displayed lines and tag metadata for a single file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileHits {
    /// Workspace-relative path with `/` separators.
    pub path: PathKey,
    /// File version tag (`None` in `files` mode).
    pub tag: Option<Tag>,
    /// Displayed line rows (matches and any context lines) in ascending line order.
    pub lines: Vec<DisplayedLine>,
    /// Remaining matches in this file beyond the displayed rows.
    pub remaining_in_file: usize,
}

impl FileHits {
    /// Return the 1-based line numbers displayed for this file (to record as seen).
    pub fn line_numbers(&self) -> Vec<LineNo> {
        self.lines.iter().map(|l| l.line).collect()
    }
}

/// One displayed line row for a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayedLine {
    /// 1-based line number.
    pub line: LineNo,
    /// `true` if the line matched the pattern, `false` for context lines.
    pub is_match: bool,
    /// `true` if the line exceeded 300 bytes and was windowed.
    pub truncated: bool,
}

/// Supplies a [`Tag`] for a matched file so callers (such as `mc-store`) can register snapshots.
pub trait TagProvider {
    fn tag_for(&mut self, path: &PathKey, text: &str) -> Tag;
}

impl<F> TagProvider for F
where
    F: FnMut(&PathKey, &str) -> Tag,
{
    fn tag_for(&mut self, path: &PathKey, text: &str) -> Tag {
        self(path, text)
    }
}

/// Default [`TagProvider`] stub computing `xxh3_64(text) & 0xFFFF`.
#[derive(Clone, Copy, Debug, Default)]
pub struct Xxh3TagProvider;

impl TagProvider for Xxh3TagProvider {
    fn tag_for(&mut self, _path: &PathKey, text: &str) -> Tag {
        default_tag(text)
    }
}

/// Compute the default 16-bit tag (`xxh3_64 & 0xFFFF`) for a file's text.
pub fn default_tag(text: &str) -> Tag {
    Tag((xxh3_64(text.as_bytes()) & 0xFFFF) as u16)
}

/// Errors returned when validating or executing a search request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchError {
    InvalidOption(String),
    InvalidPattern(String),
    InvalidGlob(String),
    PathNotFound(String),
}

impl fmt::Display for SearchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SearchError::InvalidOption(msg) => write!(f, "invalid search option: {msg}"),
            SearchError::InvalidPattern(msg) => write!(f, "invalid search pattern: {msg}"),
            SearchError::InvalidGlob(msg) => write!(f, "invalid path glob: {msg}"),
            SearchError::PathNotFound(path) => write!(f, "search path not found: {path}"),
        }
    }
}

impl std::error::Error for SearchError {}

/// Execute a search under `workspace_root` using the default [`Xxh3TagProvider`].
pub fn search(workspace_root: &Path, req: &SearchRequest) -> Result<SearchResult, SearchError> {
    let mut provider = Xxh3TagProvider;
    search_with_tags(workspace_root, req, &mut provider)
}

/// Execute a search under `workspace_root` using a caller-supplied [`TagProvider`].
pub fn search_with_tags<T: TagProvider + ?Sized>(
    workspace_root: &Path,
    req: &SearchRequest,
    tags: &mut T,
) -> Result<SearchResult, SearchError> {
    engine::execute_search(workspace_root, req, tags)
}
