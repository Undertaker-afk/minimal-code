//! First parse-error position (PLAN.md §8.4 parse check).

use tree_sitter::{Node, Tree};

/// 1-based `(line, byte_column)` of the leftmost error or missing node.
///
/// Column is tree-sitter's byte column, plus one. `None` when the tree has no error node.
pub(crate) fn first_error_position(tree: &Tree) -> Option<(u32, u32)> {
    let mut stack = vec![tree.root_node()];
    while let Some(node) = stack.pop() {
        if node.is_error() || node.is_missing() {
            let point = node.start_position();
            return Some((point.row as u32 + 1, point.column as u32 + 1));
        }
        if node.has_error() {
            let children = all_children(node);
            stack.extend(children.into_iter().rev());
        }
    }
    None
}

fn all_children(node: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = node.walk();
    node.children(&mut cursor).collect()
}
