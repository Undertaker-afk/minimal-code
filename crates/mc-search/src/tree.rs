use std::collections::BTreeMap;
use std::fmt::Write;

use mc_core::PathKey;

use crate::engine::{RenderedFile, plural};

enum TreeNode<F> {
    Dir(BTreeMap<String, TreeNode<F>>),
    File(F),
}

/// Format search match results as a prefix-folded directory tree with edit-ready anchors.
pub(crate) fn format_search_tree(
    files: &[RenderedFile],
    displayed_matches: usize,
    next_skip: Option<usize>,
) -> String {
    let mut root: BTreeMap<String, TreeNode<&RenderedFile>> = BTreeMap::new();
    for file in files {
        insert_path(&mut root, &file.path, file);
    }

    let has_ctx = files.iter().any(|f| f.rows.iter().any(|r| !r.is_match));

    let mut out = String::new();
    render_dir_children(
        &root,
        0,
        &mut |file, depth, out| {
            let indent = " ".repeat(depth);
            let row_indent = " ".repeat(depth + 1);
            let name = file_basename(&file.path);
            let _ = writeln!(out, "{indent}{name}#{}", file.tag);

            for row in &file.rows {
                if has_ctx {
                    let marker = if row.is_match { '*' } else { ' ' };
                    let _ = writeln!(out, "{row_indent}{marker}{}:{}", row.line, row.text);
                } else {
                    let _ = writeln!(out, "{row_indent}{}:{}", row.line, row.text);
                }
            }

            if file.remaining_in_file > 0 {
                let _ = writeln!(
                    out,
                    "{row_indent}+{} more in file; search path={}",
                    file.remaining_in_file, file.path
                );
            }
        },
        &mut out,
    );

    let file_count = files.len();
    let m_word = plural(displayed_matches, "match", "matches");
    let f_word = plural(file_count, "file", "files");
    if let Some(skip) = next_skip {
        let _ = write!(
            out,
            "[{displayed_matches} {m_word} in {file_count} {f_word}; more: skip={skip}]"
        );
    } else {
        let _ = write!(
            out,
            "[{displayed_matches} {m_word} in {file_count} {f_word}]"
        );
    }
    out
}

/// Format `files`-mode results as a prefix-folded directory tree (paths only).
pub(crate) fn format_files_tree(paths: &[PathKey], next_skip: Option<usize>) -> String {
    let mut root: BTreeMap<String, TreeNode<&PathKey>> = BTreeMap::new();
    for p in paths {
        insert_path(&mut root, p, p);
    }

    let mut out = String::new();
    render_dir_children(
        &root,
        0,
        &mut |path, depth, out| {
            let indent = " ".repeat(depth);
            let name = file_basename(path);
            let _ = writeln!(out, "{indent}{name}");
        },
        &mut out,
    );

    let file_count = paths.len();
    let f_word = plural(file_count, "file", "files");
    if let Some(skip) = next_skip {
        let _ = write!(out, "[{file_count} {f_word}; more: skip={skip}]");
    } else {
        let _ = write!(out, "[{file_count} {f_word}]");
    }
    out
}

fn insert_path<F>(root: &mut BTreeMap<String, TreeNode<F>>, path: &PathKey, leaf: F) {
    let parts: Vec<&str> = path.0.split('/').filter(|s| !s.is_empty()).collect();
    if parts.is_empty() {
        return;
    }

    let mut cur = root;
    for dir in &parts[..parts.len() - 1] {
        let entry = cur
            .entry((*dir).to_string())
            .or_insert_with(|| TreeNode::Dir(BTreeMap::new()));
        match entry {
            TreeNode::Dir(children) => cur = children,
            TreeNode::File(_) => return,
        }
    }
    cur.insert(parts[parts.len() - 1].to_string(), TreeNode::File(leaf));
}

fn render_dir_children<F, R>(
    children: &BTreeMap<String, TreeNode<F>>,
    depth: usize,
    render_file: &mut R,
    out: &mut String,
) where
    R: FnMut(&F, usize, &mut String),
{
    for (name, node) in children {
        match node {
            TreeNode::File(f) => render_file(f, depth, out),
            TreeNode::Dir(sub) => {
                let (folded_label, leaf_dir) = fold_dir(name, sub);
                let indent = " ".repeat(depth);
                let _ = writeln!(out, "{indent}{folded_label}/");
                render_dir_children(leaf_dir, depth + 1, render_file, out);
            }
        }
    }
}

fn fold_dir<'a, F>(
    first_name: &str,
    mut children: &'a BTreeMap<String, TreeNode<F>>,
) -> (String, &'a BTreeMap<String, TreeNode<F>>) {
    let mut parts = vec![first_name.to_string()];
    while children.len() == 1 {
        let Some((only_name, only_node)) = children.iter().next() else {
            break;
        };
        match only_node {
            TreeNode::Dir(next_children) => {
                parts.push(only_name.clone());
                children = next_children;
            }
            TreeNode::File(_) => break,
        }
    }
    (parts.join("/"), children)
}

fn file_basename(path: &PathKey) -> &str {
    path.0.rsplit('/').next().unwrap_or(&path.0)
}
