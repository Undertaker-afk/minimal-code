//! Byte-stable result strings (PLAN.md Appendix C) and their renderers.
//!
//! The `*_TEMPLATE` constants that Appendix C defines are copied verbatim (a test checks they still appear in
//! PLAN.md). Strings the plan does not define are marked "not in Appendix C" and listed in the crate docs.
//! Placeholders are filled in one pass, so substituted text is never re-scanned.

use mc_core::Tag;

pub const MISSING_TAG_TEMPLATE: &str = "Error[missing_tag] {path}: header needs its tag, e.g. [{path}#{cur}].";
pub const UNKNOWN_TAG_TEMPLATE: &str =
    "Error[unknown_tag] #{tag} was never shown for {path}; current is [{path}#{cur}]:";
pub const OTHER_FILE_TAG_TEMPLATE: &str =
    "Error[other_file_tag] #{tag} belongs to {other}; this file is [{path}#{cur}].";
pub const STALE_TEMPLATE: &str = "Error[stale] {path}: lines {a}-{b} changed after #{tag}. Current [{path}#{cur}]:";
pub const STALE_TAIL_TEMPLATE: &str = "Resend against #{cur}.";
pub const UNSEEN_TEMPLATE: &str = "Error[unseen] {path}#{tag}: lines {ranges} were not shown to you. Now shown:";
pub const UNSEEN_TAIL: &str = "Resend if still correct.";
pub const OUT_OF_RANGE_TEMPLATE: &str = "Error[out_of_range] {path}#{tag} has {n} lines; {op} is outside it.";
pub const OVERLAP_TEMPLATE: &str = "Error[overlap] {op1} overlaps {op2}; merge them into one op.";
pub const NO_CHANGE_TEMPLATE: &str = "No change: the {path} section leaves the file identical; nothing written.";
pub const NO_CHANGE_HARD_TEMPLATE: &str =
    "Error[no_change] third identical no-op on {path}; re-read or change approach.";
pub const FILE_NOT_FOUND_TEMPLATE: &str = "Error[file_not_found] {path}{suggestion}. New files: write.";
pub const PROTECTED_TEMPLATE: &str = "Error[protected] {path} is {reason}; edit its source instead.";
pub const WRITE_FAILED_TEMPLATE: &str = "Error[write_failed] {path}: {os_error}; nothing written.";

pub const REMAPPED_TEMPLATE: &str = "remapped from #{old} ({+d} lines)";
pub const ECHO_ABOVE_TEMPLATE: &str = "dropped echoed line {n} above PUT {a}.={b}";
pub const PARSE_INTRODUCED_TEMPLATE: &str = "parse error introduced at {line}:{col}";

// --- Not in Appendix C -------------------------------------------------------------------------------------------

/// Mirror of the "above" echo warning for a trailing echo (§7.3.3 rule 8 names both sides).
pub const ECHO_BELOW_TEMPLATE: &str = "dropped echoed line {n} below PUT {a}.={b}";
/// Rule 8: "the body is applied literally with a warning" (inexact echo, or trimming would empty the body).
pub const ECHO_KEPT_TEMPLATE: &str = "kept row restating line {n} {side} PUT {a}.={b}";
/// §7.3.3 rule 2: exactly repeated ranges coalesce to the last body with a warning.
pub const COALESCED_TEMPLATE: &str = "coalesced repeated {op}; kept the later body";
/// `[PATH#NEW]` on a file that exists.
pub const EXISTS_TEMPLATE: &str = "Error[exists] {path} already exists as [{path}#{cur}]; edit it against that tag.";
/// `MV DEST` onto a file that exists.
pub const MV_EXISTS_TEMPLATE: &str = "Error[exists] MV target {dest} already exists; pick a new path.";
/// `PUT N*:` / `CUT N*` where line N opens no multi-line block.
pub const NO_BLOCK_TEMPLATE: &str = "Error[no_block] {path}#{tag}: line {n} opens no multi-line block; use a range.";
/// Paste of a register nothing was cut into.
pub const REGISTER_TEMPLATE: &str = "Error[register] {reg} is empty; CUT into it first.";
/// Binary, non-UTF-8, too large, not a regular file, invalid path.
pub const UNSUPPORTED_TEMPLATE: &str = "Error[unsupported] {path}: {reason}.";
/// I/O failure while loading.
pub const IO_TEMPLATE: &str = "Error[io] {path}: {os_error}.";
/// Amplification limit (§3.4, 100 000 expanded lines).
pub const TOO_LARGE_TEMPLATE: &str = "Error[too_large] {path}: the edit expands to {k} lines (limit {max}).";
/// `replace`: nothing matched at any cascade stage.
pub const NO_MATCH_TEMPLATE: &str =
    "Error[no_match] {path}: old_string not found; re-read the region and copy it exactly.";
/// `replace`: several candidates at the first stage that matched.
pub const AMBIGUOUS_TEMPLATE: &str =
    "Error[ambiguous] {path}: old_string matches {k} places (lines {lines}); add surrounding lines or set replace_all.";
/// `replace`: empty `old_string`.
pub const EMPTY_OLD_TEMPLATE: &str = "Error[no_match] {path}: old_string is empty; use write for new files.";
/// `replace`: a fuzzy stage matched.
pub const FUZZY_TEMPLATE: &str = "matched with {stage}";
/// Result line of `[PATH#NEW]` (mirrors `write`, §7.4).
pub const CREATED_TEMPLATE: &str = "created · {n} lines";
/// Result line of `REM`.
pub const REMOVED_TEMPLATE: &str = "[{path}] removed";
/// Status word of `MV`.
pub const MOVED_TEMPLATE: &str = "ok · moved from {src}";

/// Fill placeholders in one pass.
pub(crate) fn fill(template: &str, vars: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len() + 32);
    let mut rest = template;
    'outer: while !rest.is_empty() {
        for (ph, val) in vars {
            if let Some(tail) = rest.strip_prefix(ph) {
                out.push_str(val);
                rest = tail;
                continue 'outer;
            }
        }
        let c = rest.chars().next().unwrap_or_default();
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// `3`, `3-5`, joined by `, ` (the `{ranges}` placeholder).
pub fn format_ranges(ranges: &[(u32, u32)]) -> String {
    ranges
        .iter()
        .map(|&(a, b)| if a == b { a.to_string() } else { format!("{a}-{b}") })
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn missing_tag(path: &str, cur: Tag) -> String {
    fill(MISSING_TAG_TEMPLATE, &[("{path}", path), ("{cur}", &cur.to_string())])
}

pub fn unknown_tag(tag: &str, path: &str, cur: Tag) -> String {
    fill(
        UNKNOWN_TAG_TEMPLATE,
        &[("{tag}", tag), ("{path}", path), ("{cur}", &cur.to_string())],
    )
}

pub fn other_file_tag(tag: Tag, other: &str, path: &str, cur: Tag) -> String {
    fill(
        OTHER_FILE_TAG_TEMPLATE,
        &[
            ("{tag}", &tag.to_string()),
            ("{other}", other),
            ("{path}", path),
            ("{cur}", &cur.to_string()),
        ],
    )
}

/// `ranges` in the tagged version's numbering. One range fills `{a}-{b}` literally; several are listed.
pub fn stale(path: &str, ranges: &[(u32, u32)], tag: Tag, cur: Tag) -> String {
    let (a, b) = match ranges {
        [(a, b)] => (a.to_string(), b.to_string()),
        _ => {
            let list = ranges
                .iter()
                .map(|(a, b)| format!("{a}-{b}"))
                .collect::<Vec<_>>()
                .join(", ");
            // "{a}-{b}" becomes the whole list: "lines 3-5, 9-9 changed".
            let (head, tail) = list.split_once('-').unwrap_or((list.as_str(), ""));
            (head.to_string(), tail.to_string())
        }
    };
    fill(
        STALE_TEMPLATE,
        &[
            ("{path}", path),
            ("{a}", &a),
            ("{b}", &b),
            ("{tag}", &tag.to_string()),
            ("{cur}", &cur.to_string()),
        ],
    )
}

pub fn stale_tail(cur: Tag) -> String {
    fill(STALE_TAIL_TEMPLATE, &[("{cur}", &cur.to_string())])
}

pub fn unseen(path: &str, tag: Tag, ranges: &[(u32, u32)]) -> String {
    fill(
        UNSEEN_TEMPLATE,
        &[
            ("{path}", path),
            ("{tag}", &tag.to_string()),
            ("{ranges}", &format_ranges(ranges)),
        ],
    )
}

/// `tag` is the displayed tag text (`7C1E` or `NEW`).
pub fn out_of_range(path: &str, tag: &str, n: u32, op: &str) -> String {
    fill(
        OUT_OF_RANGE_TEMPLATE,
        &[("{path}", path), ("{tag}", tag), ("{n}", &n.to_string()), ("{op}", op)],
    )
}

pub fn overlap(op1: &str, op2: &str) -> String {
    fill(OVERLAP_TEMPLATE, &[("{op1}", op1), ("{op2}", op2)])
}

pub fn no_change(path: &str) -> String {
    fill(NO_CHANGE_TEMPLATE, &[("{path}", path)])
}

pub fn no_change_hard(path: &str) -> String {
    fill(NO_CHANGE_HARD_TEMPLATE, &[("{path}", path)])
}

/// `suggestion` is empty or starts with a space (` (did you mean src/a.rs?)`).
pub fn file_not_found(path: &str, suggestion: &str) -> String {
    fill(
        FILE_NOT_FOUND_TEMPLATE,
        &[("{path}", path), ("{suggestion}", suggestion)],
    )
}

pub fn protected(path: &str, reason: &str) -> String {
    fill(PROTECTED_TEMPLATE, &[("{path}", path), ("{reason}", reason)])
}

pub fn write_failed(path: &str, os_error: &str) -> String {
    fill(WRITE_FAILED_TEMPLATE, &[("{path}", path), ("{os_error}", os_error)])
}

/// `offsets` are the distinct line shifts (new − old) of the remapped ops, e.g. `+3` or `+3/-1`.
pub fn remapped(old: Tag, offsets: &[i64]) -> String {
    let d = offsets.iter().map(|d| format!("{d:+}")).collect::<Vec<_>>().join("/");
    fill(REMAPPED_TEMPLATE, &[("{old}", &old.to_string()), ("{+d}", &d)])
}

pub fn echo_above(n: u32, a: u32, b: u32) -> String {
    fill(
        ECHO_ABOVE_TEMPLATE,
        &[
            ("{n}", &n.to_string()),
            ("{a}", &a.to_string()),
            ("{b}", &b.to_string()),
        ],
    )
}

pub fn echo_below(n: u32, a: u32, b: u32) -> String {
    fill(
        ECHO_BELOW_TEMPLATE,
        &[
            ("{n}", &n.to_string()),
            ("{a}", &a.to_string()),
            ("{b}", &b.to_string()),
        ],
    )
}

/// `side` is `above` or `below`.
pub fn echo_kept(n: u32, side: &str, a: u32, b: u32) -> String {
    fill(
        ECHO_KEPT_TEMPLATE,
        &[
            ("{n}", &n.to_string()),
            ("{side}", side),
            ("{a}", &a.to_string()),
            ("{b}", &b.to_string()),
        ],
    )
}

pub fn parse_introduced(line: u32, col: u32) -> String {
    fill(
        PARSE_INTRODUCED_TEMPLATE,
        &[("{line}", &line.to_string()), ("{col}", &col.to_string())],
    )
}

pub fn coalesced(op: &str) -> String {
    fill(COALESCED_TEMPLATE, &[("{op}", op)])
}

pub fn exists(path: &str, cur: Tag) -> String {
    fill(EXISTS_TEMPLATE, &[("{path}", path), ("{cur}", &cur.to_string())])
}

pub fn mv_exists(dest: &str) -> String {
    fill(MV_EXISTS_TEMPLATE, &[("{dest}", dest)])
}

pub fn no_block(path: &str, tag: Tag, n: u32) -> String {
    fill(
        NO_BLOCK_TEMPLATE,
        &[("{path}", path), ("{tag}", &tag.to_string()), ("{n}", &n.to_string())],
    )
}

/// `reg` as displayed: `@name`, or `the anonymous register`.
pub fn register(reg: &str) -> String {
    fill(REGISTER_TEMPLATE, &[("{reg}", reg)])
}

pub fn unsupported(path: &str, reason: &str) -> String {
    fill(UNSUPPORTED_TEMPLATE, &[("{path}", path), ("{reason}", reason)])
}

pub fn io(path: &str, os_error: &str) -> String {
    fill(IO_TEMPLATE, &[("{path}", path), ("{os_error}", os_error)])
}

pub fn too_large(path: &str, k: usize, max: usize) -> String {
    fill(
        TOO_LARGE_TEMPLATE,
        &[("{path}", path), ("{k}", &k.to_string()), ("{max}", &max.to_string())],
    )
}

pub fn no_match(path: &str) -> String {
    fill(NO_MATCH_TEMPLATE, &[("{path}", path)])
}

pub fn ambiguous(path: &str, lines: &[u32]) -> String {
    let list = lines.iter().map(u32::to_string).collect::<Vec<_>>().join(", ");
    fill(
        AMBIGUOUS_TEMPLATE,
        &[("{path}", path), ("{k}", &lines.len().to_string()), ("{lines}", &list)],
    )
}

pub fn empty_old(path: &str) -> String {
    fill(EMPTY_OLD_TEMPLATE, &[("{path}", path)])
}

pub fn fuzzy(stage: &str) -> String {
    fill(FUZZY_TEMPLATE, &[("{stage}", stage)])
}

pub fn created(n: u32) -> String {
    fill(CREATED_TEMPLATE, &[("{n}", &n.to_string())])
}

pub fn removed(path: &str) -> String {
    fill(REMOVED_TEMPLATE, &[("{path}", path)])
}

pub fn moved(src: &str) -> String {
    fill(MOVED_TEMPLATE, &[("{src}", src)])
}
