//! Tree-sitter language registry, per-text parse cache, structural outlines,
//! block boundary resolution, construct identity, and parse-regression checks.

mod block;
mod cache;
mod errors;
mod lang;
mod lines;
mod outline;
mod symbol;

use std::cell::RefCell;

use mc_core::LineNo;

pub use cache::{DEFAULT_CACHE_CAPACITY, DEFAULT_MAX_CACHE_BYTES, SyntaxCache};
pub use lang::Lang;
pub use mc_text::LineRange;
pub use outline::Outline;
pub use symbol::Symbol;

thread_local! {
    static DEFAULT_CACHE: RefCell<SyntaxCache> = RefCell::new(SyntaxCache::new());
}

/// Render a structural outline of `text` in `lang` (PLAN.md §7.1.3), using the thread-local parse cache.
pub fn outline(text: &str, lang: Lang) -> Outline {
    DEFAULT_CACHE.with(|cache| cache.borrow_mut().outline(text, lang))
}

/// Resolve `opener_line` (1-based) to the inclusive 1-based end line of the multi-line block
/// starting on that line (PLAN.md §3.3, §8.4), using the thread-local parse cache.
pub fn block_end(text: &str, lang: Lang, opener_line: LineNo) -> Option<LineNo> {
    DEFAULT_CACHE.with(|cache| cache.borrow_mut().block_end(text, lang, opener_line))
}

/// Return the enclosing construct chain `(node_kind, trimmed_opener_text)` at `line` (1-based),
/// ordered innermost first (PLAN.md §8.4), using the thread-local parse cache.
pub fn enclosing_chain(text: &str, lang: Lang, line: LineNo) -> Vec<(String, String)> {
    DEFAULT_CACHE.with(|cache| cache.borrow_mut().enclosing_chain(text, lang, line))
}

/// Return `true` if `text` has any tree-sitter parse error or missing node in `lang` (PLAN.md §8.4).
pub fn has_parse_errors(text: &str, lang: Lang) -> bool {
    DEFAULT_CACHE.with(|cache| cache.borrow_mut().has_parse_errors(text, lang))
}

/// 1-based `(line, byte_column)` of the first error or missing node.
///
/// `None` when `text` parses cleanly, or when the parser produces no tree.
/// Column is a byte column, matching tree-sitter's `Point`.
pub fn first_parse_error(text: &str, lang: Lang) -> Option<(u32, u32)> {
    DEFAULT_CACHE.with(|cache| cache.borrow_mut().first_parse_error(text, lang))
}

/// Named constructs in source order (kind, name, `::` path, line range, nesting depth).
///
/// `None` when the parser produces no tree.
pub fn symbols(text: &str, lang: Lang) -> Option<Vec<Symbol>> {
    DEFAULT_CACHE.with(|cache| cache.borrow_mut().symbols(text, lang))
}

/// Symbols matching `query`.
///
/// `query` is a bare name (`apply_ops`) or a qualified form (`Applier::apply_ops`,
/// `Greeter.greet`). `.` and `::` are the same separator. A qualified query also matches
/// a longer path that ends at those segments (`Point::long_fn` matches `app::Point::long_fn`).
///
/// `None` when the parser produces no tree. `Some([])` when the file parses but nothing matches.
pub fn find_symbols(text: &str, lang: Lang, query: &str) -> Option<Vec<Symbol>> {
    DEFAULT_CACHE.with(|cache| cache.borrow_mut().find_symbols(text, lang, query))
}
