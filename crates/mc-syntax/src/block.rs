//! Block end resolution (`N*` operations) and enclosing construct chains (construct identity).

use mc_core::LineNo;
use tree_sitter::{Node, Tree};

use crate::lang::Lang;
use crate::lines::LineIndex;

/// Resolve `opener_line` (1-based) to the inclusive 1-based end line of the multi-line
/// syntactic block opening on that line.
///
/// Returns `None` if `opener_line` is out of bounds, blank, a closer/inner/single-line
/// construct, or a non-first line in a leading doc-comment / attribute / decorator run.
pub(crate) fn block_end(text: &str, lang: Lang, tree: &Tree, opener_line: LineNo) -> Option<LineNo> {
    let idx = LineIndex::new(text);
    if opener_line == 0 || opener_line > idx.line_count() {
        return None;
    }
    let anchor_byte = idx.first_non_ws_byte(opener_line)?;
    let root = tree.root_node();

    // Check if `opener_line` starts a leading sibling doc-comment / attribute run attached to
    // the immediately following declaration (Rust `///`/`#[...]`, JS/TS JSDoc, Go `//`, C/C++ doc).
    if let Some(trivia_node) = find_outermost_starting_on(&idx, lang, root, anchor_byte, opener_line)
        && is_leading_trivia(lang, trivia_node, text)
    {
        return resolve_trivia_attached_end(&idx, lang, trivia_node, text, opener_line);
    }

    // Standard multi-line AST node resolution: find the outermost non-root named node
    // starting on `opener_line` whose effective end line is strictly after `opener_line`.
    let node = root.named_descendant_for_byte_range(anchor_byte, anchor_byte)?;
    let mut best: Option<Node<'_>> = None;
    let mut cur = Some(node);
    while let Some(n) = cur {
        if n.parent().is_none() || is_document_wrapper(lang, n) {
            break;
        }
        if !n.is_error()
            && idx.node_start_line(n) == opener_line
            && idx.node_end_line(n) > opener_line
            && !is_leading_trivia(lang, n, text)
        {
            best = Some(n);
        }
        cur = n.parent();
    }

    best.map(|n| idx.node_end_line(n))
}

/// Innermost-first chain of `(node_kind, trimmed_opener_text)` enclosing `line` (1-based).
pub(crate) fn enclosing_chain(text: &str, tree: &Tree, line: LineNo) -> Vec<(String, String)> {
    let idx = LineIndex::new(text);
    if line == 0 || line > idx.line_count() {
        return Vec::new();
    }
    let Some((line_start, _)) = idx.line_span(line) else {
        return Vec::new();
    };
    let anchor_byte = idx.first_non_ws_byte(line).unwrap_or(line_start);
    let Some(mut cur) = tree
        .root_node()
        .named_descendant_for_byte_range(anchor_byte, anchor_byte)
    else {
        return Vec::new();
    };

    let mut chain = Vec::new();
    loop {
        if cur.parent().is_none() {
            break;
        }
        if !cur.is_error() && !is_same_line_leaf(&idx, cur) {
            chain.push((cur.kind().to_string(), idx.node_opener_text(cur).to_string()));
        }
        match cur.parent() {
            Some(p) => cur = p,
            None => break,
        }
    }
    chain
}

fn is_same_line_leaf(idx: &LineIndex<'_>, node: Node<'_>) -> bool {
    node.named_child_count() == 0
        && idx.node_start_line(node) == idx.node_end_line(node)
        && node
            .parent()
            .is_some_and(|p| p.parent().is_some() && idx.node_start_line(p) == idx.node_start_line(node))
}

fn is_document_wrapper(lang: Lang, node: Node<'_>) -> bool {
    match lang {
        Lang::Yaml => {
            matches!(node.kind(), "stream" | "document" | "block_node" | "block_mapping")
                && node
                    .parent()
                    .is_none_or(|p| matches!(p.kind(), "stream" | "document" | "block_node"))
        }
        Lang::Markdown => node.kind() == "document",
        _ => false,
    }
}

fn find_outermost_starting_on<'t>(
    idx: &LineIndex<'_>,
    lang: Lang,
    root: Node<'t>,
    anchor_byte: usize,
    line: LineNo,
) -> Option<Node<'t>> {
    let mut cur = root.named_descendant_for_byte_range(anchor_byte, anchor_byte);
    let mut best = None;
    while let Some(n) = cur {
        if n.parent().is_none() || is_document_wrapper(lang, n) {
            break;
        }
        if idx.node_start_line(n) == line {
            best = Some(n);
        }
        cur = n.parent();
    }
    best
}

pub(crate) fn is_leading_trivia(lang: Lang, node: Node<'_>, text: &str) -> bool {
    let kind = node.kind();
    let slice = &text[node.start_byte()..node.end_byte().min(text.len())];
    match lang {
        Lang::Rust => match kind {
            "attribute_item" => true,
            "line_comment" => slice.starts_with("///"),
            "block_comment" => slice.starts_with("/**") && !slice.starts_with("/**/"),
            _ => false,
        },
        Lang::TypeScript | Lang::Tsx | Lang::JavaScript => match kind {
            "decorator" => true,
            "comment" => slice.starts_with("/**") && !slice.starts_with("/**/"),
            _ => false,
        },
        Lang::Go => kind == "comment",
        Lang::C | Lang::Cpp => match kind {
            "comment" => {
                slice.starts_with("///")
                    || slice.starts_with("//!")
                    || (slice.starts_with("/**") && !slice.starts_with("/**/"))
            }
            _ => false,
        },
        _ => false,
    }
}

fn is_plain_comment(node: Node<'_>) -> bool {
    matches!(node.kind(), "line_comment" | "block_comment" | "comment")
}

fn resolve_trivia_attached_end(
    idx: &LineIndex<'_>,
    lang: Lang,
    first: Node<'_>,
    text: &str,
    opener_line: LineNo,
) -> Option<LineNo> {
    // Must be the first node in a contiguous leading trivia run (no preceding adjacent trivia).
    if let Some(prev) = first.prev_named_sibling()
        && is_leading_trivia(lang, prev, text)
        && idx.node_end_line(prev).saturating_add(1) >= idx.node_start_line(first)
    {
        return None;
    }

    let mut last_trivia = first;
    let mut next = first.next_named_sibling();
    while let Some(sibling) = next {
        if is_leading_trivia(lang, sibling, text)
            && idx.node_start_line(sibling) <= idx.node_end_line(last_trivia).saturating_add(1)
        {
            last_trivia = sibling;
            next = sibling.next_named_sibling();
        } else {
            break;
        }
    }

    let item = next?;
    if is_plain_comment(item) {
        return None;
    }
    if idx.node_start_line(item) > idx.node_end_line(last_trivia).saturating_add(1) {
        return None;
    }
    let end = idx.node_end_line(item);
    (end > opener_line).then_some(end)
}
