//! Per-text tree-sitter parse cache keyed by `(Lang, xxh3_64, len)` with exact-text verification.

use std::collections::VecDeque;
use std::sync::Arc;

use mc_core::LineNo;
use tree_sitter::{Parser, Tree};
use xxhash_rust::xxh3::xxh3_64;

use crate::block;
use crate::errors;
use crate::lang::Lang;
use crate::outline::{self, Outline};
use crate::symbol::{self, Symbol};

/// Default number of parsed `(Lang, text)` entries retained per [`SyntaxCache`].
pub const DEFAULT_CACHE_CAPACITY: usize = 32;

/// Maximum text byte length retained in the cache (4 MiB, matching snapshot retention bounds).
pub const DEFAULT_MAX_CACHE_BYTES: usize = 4 * 1024 * 1024;

struct CacheEntry {
    lang: Lang,
    hash: u64,
    text: Arc<str>,
    tree: Tree,
}

/// Bounded LRU parse cache paired with a reusable `tree_sitter::Parser`.
pub struct SyntaxCache {
    parser: Parser,
    entries: VecDeque<CacheEntry>,
    capacity: usize,
    max_bytes: usize,
    hits: u64,
    misses: u64,
}

impl Default for SyntaxCache {
    fn default() -> Self {
        Self::new()
    }
}

impl SyntaxCache {
    /// Create a cache with [`DEFAULT_CACHE_CAPACITY`].
    pub fn new() -> Self {
        Self::with_capacity(DEFAULT_CACHE_CAPACITY)
    }

    /// Create a cache retaining up to `capacity` parsed trees (0 disables retention).
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            parser: Parser::new(),
            entries: VecDeque::with_capacity(capacity),
            capacity,
            max_bytes: DEFAULT_MAX_CACHE_BYTES,
            hits: 0,
            misses: 0,
        }
    }

    /// Number of cache hits since creation or [`Self::clear`].
    pub fn hits(&self) -> u64 {
        self.hits
    }

    /// Number of cache misses since creation or [`Self::clear`].
    pub fn misses(&self) -> u64 {
        self.misses
    }

    /// Number of currently cached entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the cache currently holds no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Clear all cached entries and reset hit/miss counters.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.hits = 0;
        self.misses = 0;
    }

    /// Parse `text` as `lang` (or reuse the cached [`Tree`] if present) and run `f`.
    pub(crate) fn with_tree<R>(&mut self, text: &str, lang: Lang, f: impl FnOnce(&Tree) -> R) -> Option<R> {
        let hash = xxh3_64(text.as_bytes());
        if let Some(pos) = self
            .entries
            .iter()
            .position(|e| e.lang == lang && e.hash == hash && e.text.len() == text.len() && &*e.text == text)
        {
            self.hits += 1;
            // Move hit to back (MRU).
            if pos + 1 != self.entries.len()
                && let Some(entry) = self.entries.remove(pos)
            {
                self.entries.push_back(entry);
            }
            let entry = self.entries.back()?;
            return Some(f(&entry.tree));
        }

        self.misses += 1;
        let ts_lang = lang.language();
        self.parser.set_language(&ts_lang).ok()?;
        let tree = self.parser.parse(text, None)?;
        let out = f(&tree);

        if self.capacity > 0 && text.len() <= self.max_bytes {
            if self.entries.len() >= self.capacity {
                self.entries.pop_front();
            }
            self.entries.push_back(CacheEntry {
                lang,
                hash,
                text: Arc::from(text),
                tree,
            });
        }

        Some(out)
    }

    /// Compute the structural outline of `text` in `lang`.
    pub fn outline(&mut self, text: &str, lang: Lang) -> Outline {
        self.with_tree(text, lang, |tree| outline::build_outline(text, lang, tree))
            .unwrap_or_else(|| outline::empty_outline(text))
    }

    /// Resolve `opener_line` (1-based) to the inclusive 1-based end line of its multi-line block.
    pub fn block_end(&mut self, text: &str, lang: Lang, opener_line: LineNo) -> Option<LineNo> {
        self.with_tree(text, lang, |tree| block::block_end(text, lang, tree, opener_line))?
    }

    /// Return the enclosing construct chain `(node_kind, trimmed_opener_text)` at `line` (innermost first).
    pub fn enclosing_chain(&mut self, text: &str, lang: Lang, line: LineNo) -> Vec<(String, String)> {
        self.with_tree(text, lang, |tree| block::enclosing_chain(text, tree, line))
            .unwrap_or_default()
    }

    /// Return `true` if parsing `text` as `lang` produces any syntax error or missing node.
    pub fn has_parse_errors(&mut self, text: &str, lang: Lang) -> bool {
        self.with_tree(text, lang, |tree| tree.root_node().has_error())
            .unwrap_or(true)
    }

    /// 1-based `(line, byte_column)` of the first error or missing node.
    ///
    /// `None` when the text parses cleanly, or when the parser produces no tree.
    pub fn first_parse_error(&mut self, text: &str, lang: Lang) -> Option<(u32, u32)> {
        self.with_tree(text, lang, errors::first_error_position).flatten()
    }

    /// Named constructs in source order. `None` when the parser produces no tree.
    pub fn symbols(&mut self, text: &str, lang: Lang) -> Option<Vec<Symbol>> {
        self.with_tree(text, lang, |tree| symbol::collect(text, lang, tree))
    }

    /// Symbols matching `query` (bare name or `Type::method` / `Type.method`).
    ///
    /// `None` when the parser produces no tree. `Some([])` when nothing matches.
    pub fn find_symbols(&mut self, text: &str, lang: Lang, query: &str) -> Option<Vec<Symbol>> {
        let all = self.symbols(text, lang)?;
        Some(all.into_iter().filter(|sym| symbol::matches(sym, query)).collect())
    }
}
