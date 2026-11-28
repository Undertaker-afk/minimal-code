//! Byte-stable message templates (PLAN.md Appendix C) and their renderers.
//!
//! The `*_TEMPLATE` constants are copied verbatim from Appendix C (a test checks they still appear in PLAN.md);
//! placeholders are filled by plain substitution so the surrounding bytes never drift.

/// `parse`: generic rejection.
pub const PARSE_TEMPLATE: &str =
    "Error[parse] line {k}: {got:?} — expected PUT N.=M: · PUT <N: · PUT >N: · CUT N.=M · +row.";
/// `parse` (diff rows).
pub const PARSE_DIFF_ROWS_TEMPLATE: &str =
    "Error[parse] line {k}: body rows are final content — write +text; drop -/context rows.";
/// `parse` (read rows).
pub const PARSE_READ_ROW_TEMPLATE: &str =
    "Error[parse] line {k}: looks like a read row (\"{n}:…\"); body rows start with + and hold only new text.";
/// Warning: lenient spelling rewritten.
pub const NORMALISED_TEMPLATE: &str = "normalised \"{got}\" → \"{canonical}\"";
/// Warning: rows taken without their `+`.
pub const AUTO_PREFIXED_TEMPLATE: &str = "auto-prefixed {k} rows with +";
/// Warning: empty `PUT` became a `CUT` (`{a}.={b}` is replaced by the location, also `N*` for blocks).
pub const EMPTY_PUT_TEMPLATE: &str = "empty PUT treated as CUT {a}.={b}";

/// Warning for a stripped ```` ``` ```` fence. Not in Appendix C (§7.3.4 only says "strip").
pub const FENCE_STRIPPED: &str = "stripped ``` fence";
/// Warning for dropped `…` rows. Not in Appendix C (§7.3.4 says "drop + warning").
pub const ELIDED_TEMPLATE: &str = "dropped {k} copied elision rows (…)";

/// Fill placeholders in one pass, so substituted text is never re-scanned.
fn fill(template: &str, vars: &[(&str, &str)]) -> String {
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

pub fn parse(k: u32, got: &str) -> String {
    fill(
        PARSE_TEMPLATE,
        &[("{k}", &k.to_string()), ("{got:?}", &format!("{got:?}"))],
    )
}

pub fn parse_diff_rows(k: u32) -> String {
    fill(PARSE_DIFF_ROWS_TEMPLATE, &[("{k}", &k.to_string())])
}

pub fn parse_read_row(k: u32, n: &str) -> String {
    fill(PARSE_READ_ROW_TEMPLATE, &[("{k}", &k.to_string()), ("{n}", n)])
}

pub fn normalised(got: &str, canonical: &str) -> String {
    fill(NORMALISED_TEMPLATE, &[("{got}", got), ("{canonical}", canonical)])
}

pub fn auto_prefixed(k: usize) -> String {
    fill(AUTO_PREFIXED_TEMPLATE, &[("{k}", &k.to_string())])
}

/// `loc` is the cut location as displayed (`3.=5`, `9*`).
pub fn empty_put(loc: &str) -> String {
    fill(EMPTY_PUT_TEMPLATE, &[("{a}.={b}", loc)])
}

pub fn elided(k: usize) -> String {
    fill(ELIDED_TEMPLATE, &[("{k}", &k.to_string())])
}
