//! Parse-regression check (§3.4, §8.4): did this edit turn a parsing file into a non-parsing one, and where?

use mc_syntax::Lang;

/// `Some((line, col))` (1-based, column in bytes) of the first error when `old` parsed cleanly and `new` does not.
pub(crate) fn introduced_error(old: &str, new: &str, lang: Lang) -> Option<(u32, u32)> {
    if mc_syntax::has_parse_errors(old, lang) || !mc_syntax::has_parse_errors(new, lang) {
        return None;
    }
    Some(first_error(new, lang).unwrap_or((1, 1)))
}

fn first_error(text: &str, lang: Lang) -> Option<(u32, u32)> {
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&lang.language()).ok()?;
    let tree = parser.parse(text, None)?;
    let mut stack = vec![tree.root_node()];
    while let Some(node) = stack.pop() {
        if node.is_error() || node.is_missing() {
            let p = node.start_position();
            return Some((p.row as u32 + 1, p.column as u32 + 1));
        }
        if node.has_error() {
            let mut cursor = node.walk();
            let children: Vec<_> = node.children(&mut cursor).collect();
            // Reverse so the leftmost child is visited first.
            stack.extend(children.into_iter().rev());
        }
    }
    None
}
