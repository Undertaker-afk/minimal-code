//! Bounded unified diffs for one captured file change.
//!
//! Line counts cover the whole change. Only `patch` is shortened, and only on a
//! line boundary, so a consumer never sees a split UTF-8 sequence.

use imara_diff::{Algorithm, BasicLineDiffPrinter, Diff, InternedInput, UnifiedDiffConfig};

use crate::{ChangeLimits, PatchTruncationReason};

pub(crate) struct PatchBody {
    pub text: String,
    pub bytes: usize,
    pub lines: usize,
    pub added_lines: usize,
    pub removed_lines: usize,
    pub truncated: bool,
    pub truncation_reason: Option<PatchTruncationReason>,
}

pub(crate) fn project_patch(
    old_path: Option<&str>,
    new_path: Option<&str>,
    before: Option<&[u8]>,
    after: Option<&[u8]>,
    limits: &ChangeLimits,
) -> PatchBody {
    let (before_text, after_text) = match (utf8(before), utf8(after)) {
        (Some(before), Some(after)) => (before, after),
        _ => {
            return PatchBody {
                text: String::new(),
                bytes: 0,
                lines: 0,
                added_lines: 0,
                removed_lines: 0,
                truncated: true,
                truncation_reason: Some(PatchTruncationReason::NotUtf8),
            };
        }
    };
    let (full, added, removed) = unified(old_path, new_path, before_text, after_text, limits.context_lines);
    let (text, truncated, reason) = bound(&full, limits);
    let lines = count_lines(&text);
    PatchBody {
        bytes: text.len(),
        lines,
        text,
        added_lines: added,
        removed_lines: removed,
        truncated,
        truncation_reason: reason,
    }
}

fn utf8(bytes: Option<&[u8]>) -> Option<&str> {
    match bytes {
        None => Some(""),
        Some(bytes) => std::str::from_utf8(bytes).ok(),
    }
}

fn unified(
    old_path: Option<&str>,
    new_path: Option<&str>,
    before: &str,
    after: &str,
    context: u32,
) -> (String, usize, usize) {
    let input = InternedInput::new(before, after);
    let diff = Diff::compute(Algorithm::Histogram, &input);
    let added = diff.count_additions() as usize;
    let removed = diff.count_removals() as usize;
    let printer = BasicLineDiffPrinter(&input.interner);
    let mut config = UnifiedDiffConfig::default();
    config.context_len(context);
    let hunks = diff.unified_diff(&printer, config, &input).to_string();
    let mut patch = String::new();
    patch.push_str("--- ");
    patch.push_str(&header_token(old_path, "a/"));
    patch.push('\n');
    patch.push_str("+++ ");
    patch.push_str(&header_token(new_path, "b/"));
    patch.push('\n');
    patch.push_str(&hunks);
    (patch, added, removed)
}

fn header_token(path: Option<&str>, prefix: &str) -> String {
    match path {
        None => "/dev/null".to_owned(),
        Some(path) => quote(&format!("{prefix}{path}")),
    }
}

/// Quote paths that unified-diff parsers treat as special.
fn quote(label: &str) -> String {
    if label.bytes().any(|b| b <= b' ' || b == b'"' || b == b'\\') {
        let escaped = label.replace('\\', "\\\\").replace('"', "\\\"");
        format!("\"{escaped}\"")
    } else {
        label.to_owned()
    }
}

fn bound(patch: &str, limits: &ChangeLimits) -> (String, bool, Option<PatchTruncationReason>) {
    let mut out = String::new();
    let mut reason = None;
    // `index` is the number of lines already kept. The loop stops before a line
    // that would cross the line or byte cap, so the patch never splits a line.
    for (index, row) in patch.split_inclusive('\n').enumerate() {
        if index >= limits.max_patch_lines {
            reason = Some(PatchTruncationReason::MaxLinesPerFile);
            break;
        }
        if out.len() + row.len() > limits.max_patch_bytes {
            reason = Some(PatchTruncationReason::MaxBytesPerFile);
            break;
        }
        out.push_str(row);
    }
    let cut = out.len() < patch.len();
    if cut {
        strip_dangling_minus_header(&mut out);
    }
    (out, cut, if cut { reason } else { None })
}

/// A truncated patch must not end on `---` without its `+++` line.
fn strip_dangling_minus_header(text: &mut String) {
    let trimmed = text.trim_end_matches('\n');
    let last_line_start = trimmed.rfind('\n').map_or(0, |index| index + 1);
    if trimmed[last_line_start..].starts_with("--- ") {
        text.truncate(last_line_start);
    }
}

fn count_lines(text: &str) -> usize {
    if text.is_empty() { 0 } else { text.lines().count() }
}
