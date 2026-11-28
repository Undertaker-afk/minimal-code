//! Byte-stable tool strings from PLAN.md Appendix C, plus the read/write result lines in §7.1–§7.4.

use mc_core::Tag;

pub(crate) fn file_not_found(path: &str, suggestion: &str) -> String {
    format!("Error[file_not_found] {path}{suggestion}. New files: write.")
}

pub(crate) fn protected(path: &str, reason: &str) -> String {
    format!("Error[protected] {path} is {reason}; edit its source instead.")
}

pub(crate) fn unread(path: &str) -> String {
    format!("Error[unread] {path} exists and was never read; read it or use edit.")
}

pub(crate) fn write_failed(path: &str, os_error: &str) -> String {
    format!("Error[write_failed] {path}: {os_error}; nothing written.")
}

pub(crate) fn out_of_range(path: &str, tag: Tag, n: u32, op: &str) -> String {
    format!("Error[out_of_range] {path}#{tag} has {n} lines; {op} is outside it.")
}

pub(crate) fn out_of_range_entries(path: &str, n: usize, op: &str) -> String {
    format!("Error[out_of_range] {path} has {n} entries; {op} is outside it.")
}

pub(crate) fn parse(detail: &str, expected: &str) -> String {
    format!("Error[parse] line 1: {detail} — expected {expected}.")
}

pub(crate) fn binary_notice(path: &str, reason: &str) -> String {
    format!("Binary file {path} ({reason}).")
}

pub(crate) fn resolved_notice(query: &str, resolved: &str) -> String {
    format!("[resolved '{query}' → '{resolved}']")
}

pub(crate) fn created(path: &str, tag: Tag, lines: u32) -> String {
    format!("[{path}#{tag}] created · {lines} lines")
}

pub(crate) fn overwritten(path: &str, tag: Tag, lines: u32, was: u32) -> String {
    format!("[{path}#{tag}] overwritten · {lines} lines (was {was})")
}

pub(crate) fn candidates(keys: &[impl AsRef<str>]) -> String {
    let list = keys.iter().map(AsRef::as_ref).collect::<Vec<_>>().join(", ");
    format!("; candidates: {list}")
}
