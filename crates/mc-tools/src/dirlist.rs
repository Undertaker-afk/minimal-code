//! Depth-2 directory trees and paged `:all` listings (PLAN.md §7.1.4).
//!
//! Gitignore and hidden files are skipped. Entries are recent-first, then by name.
//! `mc-fs` has no directory walker, so this uses the `ignore` crate directly.

use std::path::Path;
use std::time::SystemTime;

use ignore::WalkBuilder;
use mc_fs::strip_verbatim_prefix;

use crate::messages::out_of_range_entries;
use crate::{DIR_DEPTH, DIR_ENTRY_CAP, DIR_PAGE};

pub(crate) enum ListMode {
    Tree,
    All { start: u32, end: Option<u32> },
}

pub(crate) fn list_directory(dir: &Path, label: &str, mode: ListMode) -> Result<String, String> {
    let (max_depth, cap) = match mode {
        ListMode::Tree => (DIR_DEPTH, Some(DIR_ENTRY_CAP)),
        ListMode::All { .. } => (64, None),
    };
    let root_label = root_label(label);
    let children = collect(dir, max_depth);
    let mut lines = vec![root_label];
    render_children(&children, 1, max_depth, cap, &mut lines);

    match mode {
        ListMode::Tree => Ok(finish(&lines)),
        ListMode::All { start, end } => page_lines(label, lines, start, end),
    }
}

fn page_lines(label: &str, lines: Vec<String>, start: u32, end: Option<u32>) -> Result<String, String> {
    let total = lines.len();
    if start == 0 || start as usize > total {
        let op = match end {
            Some(end) => format!(":all:{start}-{end}"),
            None if start == 1 => ":all".to_owned(),
            None => format!(":all:{start}"),
        };
        return Err(out_of_range_entries(label, total, &op));
    }
    let start_idx = start as usize;
    let end_idx = match end {
        Some(end) => (end as usize).clamp(start_idx, total),
        None => start_idx.saturating_add(DIR_PAGE - 1).min(total),
    };
    let mut text = finish(&lines[start_idx - 1..end_idx]);
    if end_idx < total {
        let next = end_idx + 1;
        let next_end = next.saturating_add(DIR_PAGE - 1).min(total);
        text.push_str(&format!("[{total} entries; more: :all:{next}-{next_end}]\n"));
    }
    Ok(text)
}

fn finish(lines: &[String]) -> String {
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

fn root_label(key: &str) -> String {
    if key.is_empty() || key == "." {
        ".".to_owned()
    } else {
        format!("{key}/")
    }
}

struct Node {
    name: String,
    is_dir: bool,
    size: u64,
    mtime: SystemTime,
    children: Vec<Node>,
}

fn collect(dir: &Path, max_depth: usize) -> Vec<Node> {
    let dir = strip_verbatim_prefix(dir);
    let mut root = Node {
        name: String::new(),
        is_dir: true,
        size: 0,
        mtime: SystemTime::UNIX_EPOCH,
        children: Vec::new(),
    };
    let mut builder = WalkBuilder::new(&dir);
    builder
        .hidden(true)
        .git_ignore(true)
        .git_global(false)
        .git_exclude(false)
        .ignore(true)
        .require_git(false)
        .parents(true)
        .follow_links(false)
        .max_depth(Some(max_depth));
    for entry in builder.build() {
        let Ok(entry) = entry else {
            continue;
        };
        if entry.depth() == 0 {
            continue;
        }
        let Some(kind) = entry.file_type() else {
            continue;
        };
        let path = strip_verbatim_prefix(entry.path());
        let Ok(rel) = path.strip_prefix(&dir) else {
            continue;
        };
        let Some(rel_str) = rel.to_str() else {
            continue;
        };
        if rel_str.is_empty() {
            continue;
        }
        let parts: Vec<&str> = rel_str.split(['/', '\\']).filter(|part| !part.is_empty()).collect();
        let meta = entry.metadata().ok();
        let mtime = meta
            .as_ref()
            .and_then(|meta| meta.modified().ok())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        let size = meta.as_ref().map(|meta| meta.len()).unwrap_or(0);
        insert(&mut root, &parts, kind.is_dir(), size, mtime);
    }
    root.children
}

fn insert(node: &mut Node, parts: &[&str], is_dir: bool, size: u64, mtime: SystemTime) {
    if parts.is_empty() {
        return;
    }
    let idx = child_index(node, parts[0]);
    if parts.len() == 1 {
        let child = &mut node.children[idx];
        child.is_dir = is_dir;
        child.size = size;
        child.mtime = mtime;
        return;
    }
    node.children[idx].is_dir = true;
    insert(&mut node.children[idx], &parts[1..], is_dir, size, mtime);
}

fn child_index(node: &mut Node, name: &str) -> usize {
    if let Some(idx) = node.children.iter().position(|child| child.name == name) {
        return idx;
    }
    node.children.push(Node {
        name: name.to_owned(),
        is_dir: false,
        size: 0,
        mtime: SystemTime::UNIX_EPOCH,
        children: Vec::new(),
    });
    node.children.len() - 1
}

fn render_children(nodes: &[Node], depth: usize, max_depth: usize, cap: Option<usize>, lines: &mut Vec<String>) {
    let mut kids: Vec<&Node> = nodes.iter().collect();
    kids.sort_by(|a, b| b.mtime.cmp(&a.mtime).then_with(|| a.name.cmp(&b.name)));
    let show = cap.unwrap_or(kids.len()).min(kids.len());
    for child in kids.iter().take(show) {
        let indent = " ".repeat(depth);
        if child.is_dir {
            lines.push(format!("{indent}{}/", child.name));
            if depth < max_depth {
                render_children(&child.children, depth + 1, max_depth, cap, lines);
            }
        } else {
            lines.push(format!("{indent}{}  {}", child.name, format_size(child.size)));
        }
    }
    if kids.len() > show {
        let indent = " ".repeat(depth);
        lines.push(format!("{indent}… {} more", kids.len() - show));
    }
}

fn format_size(bytes: u64) -> String {
    const K: u64 = 1024;
    const M: u64 = 1024 * 1024;
    if bytes < K {
        format!("{bytes}B")
    } else if bytes < M {
        format!("{:.1}k", bytes as f64 / K as f64)
    } else {
        format!("{:.1}M", bytes as f64 / M as f64)
    }
}
