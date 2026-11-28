//! Compiler locations in `run` output (PLAN.md §7.5 step 6).
//!
//! Workspace paths are normalised to `path:line:col`. A source row is rewritten as
//! `[path#TAG] N:text` and marked seen only when that row's text is the workspace
//! line. A location with no printed source stays unseen.

use std::path::Path;

use mc_core::{PathKey, Tag, VersionId};
use mc_store::{Origin, SeenSet};
use mc_text::{DEFAULT_MAX_COLS, Eol, Normalized, ReadHeader, format_header, format_read_row};

use crate::read::record;
use crate::{SeenRecord, ToolContext, ToolOutput};

/// Normalise workspace paths and anchor printed compiler source lines.
pub fn anchor_diagnostics(ctx: &mut ToolContext, output: &str) -> ToolOutput {
    let normalized = normalize_workspace_paths(ctx.fs.root(), output);
    let mut current: Option<Loaded> = None;
    let mut primary_line = 0u32;
    let mut files: Vec<FileHit> = Vec::new();
    let mut rendered = String::with_capacity(normalized.len());

    for (index, line) in normalized.split('\n').enumerate() {
        if index > 0 {
            rendered.push('\n');
        }
        let anchored = anchor_line(ctx, &mut files, current.as_ref(), primary_line, line);
        if let Some(reference) = last_reference(line) {
            primary_line = reference.line;
            current = load_file(ctx, reference.path);
        }
        rendered.push_str(anchored.as_deref().unwrap_or(line));
    }

    let mut seen = Vec::new();
    for file in &files {
        let Some((id, tag)) = file.version else {
            continue;
        };
        let ranges = file.seen.ranges().to_vec();
        if ctx
            .store
            .mark_displayed(&file.key, id, &ranges, &file.truncated)
            .is_ok()
        {
            seen.push((file.key.clone(), tag, ranges));
        }
    }
    ToolOutput::ok(rendered, seen)
}

/// Replace absolute workspace prefixes and slash-normalise relative compiler paths.
pub(crate) fn normalize_workspace_paths(root: &Path, output: &str) -> String {
    let prefixes = root_prefixes(root);
    let mut rendered = String::with_capacity(output.len());
    for (index, line) in output.split('\n').enumerate() {
        if index > 0 {
            rendered.push('\n');
        }
        rendered.push_str(&normalize_line(&prefixes, line));
    }
    rendered
}

fn anchor_line(
    ctx: &mut ToolContext,
    files: &mut Vec<FileHit>,
    current: Option<&Loaded>,
    primary_line: u32,
    line: &str,
) -> Option<String> {
    if let Some((line_no, shown)) = parse_gutter(line) {
        return rewrite_source(ctx, files, current?, line_no, shown);
    }
    let (line_no, shown) = parse_plain_numbered(line)?;
    if line_no != primary_line {
        return None;
    }
    rewrite_source(ctx, files, current?, line_no, shown)
}

fn rewrite_source(
    ctx: &mut ToolContext,
    files: &mut Vec<FileHit>,
    loaded: &Loaded,
    line_no: u32,
    shown: &str,
) -> Option<String> {
    let file_line = loaded.norm.lines.get(line_no.checked_sub(1)? as usize)?;
    if !same_source(file_line, shown) {
        return None;
    }
    let file = hit_for(ctx, files, loaded)?;
    let (row, cut) = format_read_row(line_no, file_line, DEFAULT_MAX_COLS);
    if cut {
        if !file.truncated.contains(&line_no) {
            file.truncated.push(line_no);
        }
    } else {
        file.seen.insert_line(line_no);
    }
    let header = format_header(
        &ReadHeader {
            path: &file.key.0,
            tag: file.version?.1,
            eol: file.eol,
        },
        None,
    );
    Some(format!("{header} {row}"))
}

fn same_source(file_line: &str, shown: &str) -> bool {
    file_line == shown || file_line.trim_end() == shown.trim_end()
}

fn hit_for<'a>(ctx: &mut ToolContext, files: &'a mut Vec<FileHit>, loaded: &Loaded) -> Option<&'a mut FileHit> {
    if let Some(index) = files.iter().position(|file| file.key == loaded.key) {
        return files.get_mut(index);
    }
    let call = ctx.call_id();
    let (id, tag) = record(
        &mut ctx.store,
        &loaded.key,
        &loaded.norm,
        loaded.byte_len,
        Origin::Lsp { call },
    )?;
    files.push(FileHit {
        key: loaded.key.clone(),
        eol: loaded.norm.eol,
        version: Some((id, tag)),
        seen: SeenSet::new(),
        truncated: Vec::new(),
    });
    files.last_mut()
}

struct FileHit {
    key: PathKey,
    eol: Eol,
    version: Option<(VersionId, Tag)>,
    seen: SeenSet,
    truncated: Vec<u32>,
}

struct Loaded {
    key: PathKey,
    norm: Normalized,
    byte_len: u64,
}

fn load_file(ctx: &ToolContext, path: &str) -> Option<Loaded> {
    let read = ctx.fs.read_file(path).ok()?;
    let mut norm = Normalized::from_text(&read.text);
    norm.bom = read.bom || norm.bom;
    Some(Loaded {
        key: read.path,
        norm,
        byte_len: read.meta.size,
    })
}

fn parse_gutter(line: &str) -> Option<(u32, &str)> {
    let trimmed = line.trim_start();
    let digits = leading_digits(trimmed)?;
    let rest = trimmed[digits..].trim_start();
    let rest = rest.strip_prefix('|')?;
    Some((trimmed[..digits].parse().ok()?, rest.strip_prefix(' ').unwrap_or(rest)))
}

/// `tsc --pretty` prints `LINE  source` for the primary span only.
fn parse_plain_numbered(line: &str) -> Option<(u32, &str)> {
    let trimmed = line.trim_start();
    let digits = leading_digits(trimmed)?;
    let rest = &trimmed[digits..];
    if !rest.starts_with("  ") {
        return None;
    }
    Some((trimmed[..digits].parse().ok()?, rest.trim_start()))
}

fn leading_digits(text: &str) -> Option<usize> {
    let count = text.bytes().take_while(|byte| byte.is_ascii_digit()).count();
    if count == 0 { None } else { Some(count) }
}

struct Reference<'a> {
    path: &'a str,
    line: u32,
}

fn last_reference(line: &str) -> Option<Reference<'_>> {
    let mut found = None;
    let bytes = line.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b':' {
            if let Some((line_no, _col, len)) = parse_line_col(&line[index + 1..]) {
                if let Some(path) = path_ending_at(line, index) {
                    found = Some(Reference { path, line: line_no });
                }
                index += 1 + len;
                continue;
            }
        } else if bytes[index] == b'(' {
            if let Some((line_no, _col, len)) = parse_paren_loc(&line[index + 1..]) {
                if let Some(path) = path_ending_at(line, index) {
                    found = Some(Reference { path, line: line_no });
                }
                index += 1 + len;
                continue;
            }
        }
        index += 1;
    }
    found
}

fn parse_line_col(text: &str) -> Option<(u32, u32, usize)> {
    let (line_no, line_len) = take_u32(text)?;
    let rest = text.get(line_len..)?;
    let rest = rest.strip_prefix(':')?;
    let (col, col_len) = take_u32(rest)?;
    if line_no == 0 || col == 0 {
        return None;
    }
    let after = rest.get(col_len..).unwrap_or("");
    if after.starts_with(|ch: char| ch.is_ascii_digit()) {
        return None;
    }
    Some((line_no, col, line_len + 1 + col_len))
}

fn parse_paren_loc(text: &str) -> Option<(u32, u32, usize)> {
    let (line_no, line_len) = take_u32(text)?;
    let rest = text.get(line_len..)?;
    let rest = rest.strip_prefix(',')?;
    let space = usize::from(rest.starts_with(' '));
    let rest = if space == 1 { &rest[1..] } else { rest };
    let (col, col_len) = take_u32(rest)?;
    let after = rest.get(col_len..)?;
    if line_no == 0 || col == 0 || !after.starts_with(')') {
        return None;
    }
    Some((line_no, col, line_len + 1 + space + col_len + 1))
}

fn take_u32(text: &str) -> Option<(u32, usize)> {
    let len = text.bytes().take_while(|byte| byte.is_ascii_digit()).count();
    if len == 0 {
        return None;
    }
    let value = text[..len].parse().ok()?;
    Some((value, len))
}

fn path_ending_at(line: &str, end: usize) -> Option<&str> {
    let before = line.get(..end)?;
    let mut start = before.len();
    for (index, ch) in before.char_indices().rev() {
        if is_path_char(ch) {
            start = index;
        } else {
            break;
        }
    }
    let path = before.get(start..)?.trim_end_matches('.');
    if path_looks_like_file(path) { Some(path) } else { None }
}

fn path_looks_like_file(path: &str) -> bool {
    if path.is_empty() || path.ends_with('/') || path.ends_with('\\') {
        return false;
    }
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    if name.is_empty() || name == "." || name == ".." {
        return false;
    }
    name.contains('.') || path.contains('/') || path.contains('\\')
}

fn is_path_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '/' | '\\' | '.' | '_' | '-' | '+' | '@' | '~')
}

fn root_prefixes(root: &Path) -> Vec<String> {
    let mut forms = Vec::new();
    let text = root.to_string_lossy();
    let forward = text.replace('\\', "/");
    let back = text.replace('/', "\\");
    push_prefix(&mut forms, forward.trim_end_matches('/'));
    push_prefix(&mut forms, back.trim_end_matches('\\'));
    if let Some(stripped) = forward.strip_prefix("//?/") {
        push_prefix(&mut forms, stripped.trim_end_matches('/'));
    }
    let bare = back.trim_start_matches(r"\\?\");
    push_prefix(&mut forms, &format!(r"\\?\{bare}"));
    forms.sort_by_key(|prefix| std::cmp::Reverse(prefix.len()));
    forms.dedup();
    forms
}

fn push_prefix(forms: &mut Vec<String>, prefix: &str) {
    if prefix.len() >= 2 {
        forms.push(prefix.to_string());
    }
}

fn normalize_line(prefixes: &[String], line: &str) -> String {
    let mut rest = line;
    let mut out = String::with_capacity(line.len());
    while !rest.is_empty() {
        let boundary = out.is_empty() || out.chars().next_back().is_some_and(is_boundary);
        if boundary {
            if let Some((consumed, replacement)) = rewrite_token(prefixes, rest) {
                out.push_str(&replacement);
                rest = &rest[consumed..];
                continue;
            }
        }
        let ch = rest.chars().next().expect("rest is not empty");
        out.push(ch);
        rest = &rest[ch.len_utf8()..];
    }
    out
}

fn is_boundary(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, '"' | '\'' | '(' | '[' | '=' | '`' | '<' | '>')
}

fn rewrite_token(prefixes: &[String], text: &str) -> Option<(usize, String)> {
    for prefix in prefixes {
        if !text.starts_with(prefix) {
            continue;
        }
        let after = &text[prefix.len()..];
        let sep = after.starts_with('/') || after.starts_with('\\');
        if !sep {
            continue;
        }
        let token = path_token(&after[1..]);
        return Some((prefix.len() + 1 + token.len(), token.replace('\\', "/")));
    }
    if let Some(stripped) = text.strip_prefix("./").or_else(|| text.strip_prefix(".\\")) {
        let token = path_token(stripped);
        if looks_like_location(token) {
            return Some((2 + token.len(), token.replace('\\', "/")));
        }
    }
    let token = path_token(text);
    if token.contains('\\') && !is_windows_abs(token) && looks_like_location(token) {
        return Some((token.len(), token.replace('\\', "/")));
    }
    None
}

fn path_token(text: &str) -> &str {
    let end = text
        .find(|ch: char| ch.is_whitespace() || matches!(ch, '"' | '\'' | ')' | '<' | '>' | '`'))
        .unwrap_or(text.len());
    &text[..end]
}

fn looks_like_location(token: &str) -> bool {
    last_reference(token).is_some()
}

fn is_windows_abs(token: &str) -> bool {
    let mut chars = token.chars();
    matches!(
        (chars.next(), chars.next(), chars.next()),
        (Some(drive), Some(':'), Some('\\' | '/')) if drive.is_ascii_alphabetic()
    )
}

/// Lines this call recorded as fully shown.
pub fn seen_line_count(seen: &[SeenRecord]) -> u32 {
    seen.iter()
        .flat_map(|(_, _, ranges)| ranges)
        .map(|(start, end)| end.saturating_sub(*start).saturating_add(1))
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use mc_fs::WorkspaceFs;
    use mc_store::Store;
    use std::fs;
    use std::sync::Mutex;

    fn workspace(files: &[(&str, &str)]) -> (tempfile::TempDir, ToolContext) {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in files {
            let full = dir.path().join(path);
            if let Some(parent) = full.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(full, text).unwrap();
        }
        let fs = WorkspaceFs::new(dir.path()).unwrap();
        (dir, ToolContext::new(fs, Store::default()))
    }

    #[test]
    fn absolute_reference_keeps_coordinates_and_does_not_mark_seen() {
        let (_dir, mut ctx) = workspace(&[("src/a.rs", "fn main() {}\nlet x = 1;\n")]);
        let abs = ctx.fs.root().join("src").join("a.rs");
        let output = format!("{}:2:5: error\n", abs.display());
        let anchored = anchor_diagnostics(&mut ctx, &output);
        assert_eq!(anchored.text, "src/a.rs:2:5: error\n");
        assert!(anchored.seen.is_empty());
        assert!(ctx.store.current(&PathKey("src/a.rs".into())).is_none());
    }

    #[test]
    fn sibling_prefix_is_not_rewritten() {
        let (dir, mut ctx) = workspace(&[("src/a.rs", "fn main() {}\n")]);
        let sibling = format!("{}-other\\src\\a.rs:1:1: error", dir.path().display());
        let anchored = anchor_diagnostics(&mut ctx, &sibling);
        assert!(
            anchored.text.contains("-other\\src\\a.rs:1:1: error")
                || anchored.text.contains("-other/src/a.rs:1:1: error"),
            "{}",
            anchored.text
        );
        assert!(anchored.seen.is_empty());
    }

    #[test]
    fn printed_rustc_line_is_anchored_and_context_only_when_shown() {
        let (_dir, mut ctx) = workspace(&[("src/main.rs", "fn main() {\n    let x: i32 = \"hello\";\n}\n")]);
        let abs = ctx.fs.root().join("src").join("main.rs");
        let output = format!(
            "error[E0308]: mismatched types\n  --> {}:2:9\n   |\n 1 | fn main() {{\n 2 |     let x: i32 = \"hello\";\n   |             ^^^^^^^^^ expected `i32`\n",
            abs.display()
        );
        let anchored = anchor_diagnostics(&mut ctx, &output);
        let version = ctx.store.current(&PathKey("src/main.rs".into())).unwrap();
        let tag = version.snap.tag;
        assert!(anchored.text.contains("--> src/main.rs:2:9"), "{}", anchored.text);
        assert!(
            anchored.text.contains(&format!("[src/main.rs#{tag}] 1:fn main() {{")),
            "{}",
            anchored.text
        );
        assert!(
            anchored
                .text
                .contains(&format!("[src/main.rs#{tag}] 2:    let x: i32 = \"hello\";")),
            "{}",
            anchored.text
        );
        assert!(anchored.text.contains("^^^^^^^^^ expected `i32`"), "{}", anchored.text);
        assert!(version.seen.contains(1) && version.seen.contains(2));
        assert!(!version.seen.contains(3), "the closing line was not printed");
        assert_eq!(
            anchored.seen,
            vec![(PathKey("src/main.rs".into()), tag, version.seen.ranges().to_vec())]
        );
        assert!(matches!(version.origin, Origin::Lsp { .. }));
    }

    #[test]
    fn mismatched_source_stays_unseen() {
        let (_dir, mut ctx) = workspace(&[("src/main.rs", "fn main() {}\n")]);
        let output = "  --> src/main.rs:1:1\n 1 | fn other() {}\n";
        let anchored = anchor_diagnostics(&mut ctx, output);
        assert!(anchored.text.contains("1 | fn other() {}"), "{}", anchored.text);
        assert!(anchored.seen.is_empty());
        assert!(ctx.store.current(&PathKey("src/main.rs".into())).is_none());
    }

    #[test]
    fn panic_location_without_source_is_not_seen() {
        let (_dir, mut ctx) = workspace(&[("src/lib.rs", "fn add() {}\nassert!(false);\n")]);
        let output = "thread 'tests::add' panicked at src/lib.rs:2:5:\nassertion failed\n";
        let anchored = anchor_diagnostics(&mut ctx, output);
        assert_eq!(anchored.text, output);
        assert!(anchored.seen.is_empty());
    }

    #[test]
    fn truncated_source_row_is_not_fully_seen() {
        let long = format!("let x = \"{}\";\n", "a".repeat(500));
        let (_dir, mut ctx) = workspace(&[("src/a.rs", &long)]);
        let output = format!(" --> src/a.rs:1:1\n 1 | {long}");
        let output = output.trim_end_matches('\n');
        let anchored = anchor_diagnostics(&mut ctx, output);
        assert!(anchored.text.contains("…[+"), "{}", anchored.text);
        assert!(anchored.seen.iter().all(|(_, _, ranges)| ranges.is_empty()));
        let version = ctx.store.current(&PathKey("src/a.rs".into())).unwrap();
        assert!(!version.seen.contains(1));
        assert!(version.truncated.contains(1));
    }

    #[test]
    fn pretty_tsc_primary_line_matches_and_keeps_column() {
        let (_dir, mut ctx) = workspace(&[("src/a.ts", "export {}\nlet x: number = \"hi\";\n")]);
        let output = "src/a.ts(2,5): error TS2322: Type 'string' is not assignable to type 'number'.\n\n2     let x: number = \"hi\";\n      ~~~\n";
        let anchored = anchor_diagnostics(&mut ctx, output);
        assert!(
            anchored.text.starts_with("src/a.ts(2,5): error TS2322:"),
            "{}",
            anchored.text
        );
        let version = ctx.store.current(&PathKey("src/a.ts".into())).unwrap();
        assert!(version.seen.contains(2));
        assert!(!version.seen.contains(1));
        assert!(
            anchored
                .text
                .contains(&format!("[src/a.ts#{}] 2:let x: number = \"hi\";", version.snap.tag))
        );
    }

    #[test]
    fn prior_read_keeps_its_lines_and_gains_only_the_printed_one() {
        let (_dir, mut ctx) = workspace(&[("src/a.rs", "one\ntwo\nthree\n")]);
        let root = ctx.fs.root().to_path_buf();
        let read = crate::read(&mut ctx, r#"{"path":"src/a.rs:1+1"}"#);
        assert!(!read.is_error, "{}", read.text);
        let output = format!(" --> {}\\src\\a.rs:2:1\n 2 | two\n", root.display());
        let anchored = anchor_diagnostics(&mut ctx, &output);
        assert!(anchored.text.contains("--> src/a.rs:2:1"), "{}", anchored.text);
        let version = ctx.store.current(&PathKey("src/a.rs".into())).unwrap();
        assert!(version.seen.contains(1) && version.seen.contains(2));
        assert!(!version.seen.contains(3));
    }

    #[test]
    fn diagnostic_snapshot_does_not_count_as_a_full_read() {
        let (_dir, mut ctx) = workspace(&[("src/a.rs", "value\n")]);
        let anchored = anchor_diagnostics(&mut ctx, " --> src/a.rs:1:1\n 1 | value\n");
        assert!(!anchored.seen.is_empty());
        let write = crate::write(&mut ctx, r#"{"path":"src/a.rs","content":"nope\n"}"#);
        assert!(write.is_error && write.text.contains("Error[unread]"), "{}", write.text);
    }

    #[test]
    fn integrate_uses_workspace_root_without_touching_unprinted_lines() {
        let (_dir, ctx) = workspace(&[("src/lib.rs", "pub fn answer() -> i32 { 4 }\n")]);
        let abs = ctx.fs.root().join("src").join("lib.rs");
        let ctx = Mutex::new(ctx);
        let raw = format!(
            "error: noise\n  --> {}:1:8\n   |\n 1 | pub fn answer() -> i32 {{ 4 }}\n",
            abs.display()
        );
        let mut guard = ctx.lock().unwrap();
        let output = crate::run::integrate_run_output(
            Some(&mut guard),
            std::path::Path::new("."),
            "rustc src/lib.rs",
            &raw,
            "exit 1",
            1.0,
        );
        drop(guard);
        assert!(output.text.starts_with("exit 1 · 1s\n"), "{}", output.text);
        assert!(
            output.text.contains("src/lib.rs:1:8") || output.text.contains("--> src/lib.rs:1:8"),
            "{}",
            output.text
        );
        assert_eq!(seen_line_count(&output.seen), 1);
    }
}
