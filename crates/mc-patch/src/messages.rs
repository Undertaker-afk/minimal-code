//! Byte-stable parse/validation message fragments (PLAN.md Appendix C,
//! §7.3.4 recoveries).

pub const MISSING_PUT_HEADER: &str =
    "missing PUT header; write `PUT a.=b:` (or `PUT a:+k:`) on the line before the new rows";

pub fn missing_put_header_with_rows(n: usize) -> String {
    format!("{MISSING_PUT_HEADER} ({n} row(s) follow)")
}

pub const DIFF_ROWS: &str = "body rows are final content only";
pub const READ_ROW: &str = "copied read row; body rows must start with `+`";
pub const READ_ROW_COPY: &str = "copied read row; body rows are final content only, not `2: code`";
pub const ELISION_ROW: &str = "dropped copied elision row \"…\"";
pub const FENCE_STRIPPED: &str = "stripped markdown fence";

pub fn normalised(got: &str, canonical: &str) -> String {
    format!("normalised \"{got}\" → \"{canonical}\"")
}

pub fn auto_prefixed(k: usize) -> String {
    format!("auto-prefixed {k} rows with +")
}

pub fn empty_put_as_cut(loc: &str) -> String {
    format!("empty PUT treated as CUT {loc}")
}

pub fn dropped_echoed(line_no: u32, loc: &str) -> String {
    format!("dropped echoed line {line_no} above PUT {loc}")
}

pub const BAD_HEADER: &str = "expected [path] or [path#TAG]";
pub const BAD_OP: &str = "unknown op; expected PUT, CUT, MOVE, REPLACE, or EOF";
pub const BAD_RANGE: &str = "bad range; use `a.=b`, `a:+k`, or `a:`";
pub const BODY_AFTER_NON_PUT: &str = "body rows are only valid after PUT/REPLACE";
pub const UNCLOSED_SECTION: &str = "section has no ops";
