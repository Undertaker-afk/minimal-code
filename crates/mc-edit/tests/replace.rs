//! The `replace` fallback: matching cascade and shared result shapes.

mod common;

use common::{Ws, assert_err, assert_ok};
use mc_edit::{Recovery, Status};

const SRC: &str = "fn main() {\n    let a = 1;\n    let b = 2;\n    println!(\"{}\", a + b);\n}\n";

#[test]
fn exact_match_replaces_and_previews() {
    let mut ws = Ws::new();
    ws.put("m.rs", SRC);
    let out = ws.replace("m.rs", "let b = 2;", "let b = 3;", false);
    assert_ok(&out);
    assert_eq!(ws.get("m.rs"), SRC.replace("let b = 2;", "let b = 3;"));
    let tag = ws.current_tag("m.rs");
    assert_eq!(
        out.text,
        format!("[m.rs#{tag}] ok\n2:    let a = 1;\n3:    let b = 3;\n4:    println!(\"{{}}\", a + b);")
    );
    assert!(out.warnings.is_empty());
}

#[test]
fn several_exact_matches_need_replace_all() {
    let mut ws = Ws::new();
    ws.put("a.txt", "x = 1\ny = 2\nx = 1\n");
    let out = ws.replace("a.txt", "x = 1", "x = 9", false);
    assert_err(&out, "ambiguous");
    assert_eq!(
        out.text,
        "Error[ambiguous] a.txt: old_string matches 2 places (lines 1, 3); add surrounding lines or set replace_all."
    );
    let out = ws.replace("a.txt", "x = 1", "x = 9", true);
    assert_ok(&out);
    assert_eq!(ws.get("a.txt"), "x = 9\ny = 2\nx = 9\n");
}

#[test]
fn trailing_whitespace_is_ignored_at_stage_two() {
    let mut ws = Ws::new();
    ws.put("a.txt", "alpha   \nbeta\n");
    let out = ws.replace("a.txt", "alpha\nbeta", "ALPHA\nBETA", false);
    assert_ok(&out);
    assert_eq!(ws.get("a.txt"), "ALPHA\nBETA\n");
    assert!(
        out.text
            .ends_with("Warnings:\nmatched with trailing whitespace ignored"),
        "{}",
        out.text
    );
    assert_eq!(out.ledger.recoveries, vec![Recovery::Fuzzy("trailing_ws")]);
}

#[test]
fn indentation_flexible_match_reindents_the_new_string() {
    let mut ws = Ws::new();
    ws.put("m.rs", SRC);
    let out = ws.replace(
        "m.rs",
        "let a = 1;\nlet b = 2;",
        "let a = 10;\nif a > 0 {\n    let b = 20;\n}",
        false,
    );
    assert_ok(&out);
    assert_eq!(
        ws.get("m.rs"),
        "fn main() {\n    let a = 10;\n    if a > 0 {\n        let b = 20;\n    }\n    println!(\"{}\", a + b);\n}\n"
    );
    assert!(out.text.contains("matched with indentation shifted"), "{}", out.text);

    // Negative delta: old_string over-indented.
    let mut ws = Ws::new();
    ws.put("a.py", "def f():\n  return 1\n");
    let out = ws.replace("a.py", "    return 1", "    return 2", false);
    assert_ok(&out);
    assert_eq!(ws.get("a.py"), "def f():\n  return 2\n");
}

#[test]
fn copied_read_rows_are_stripped() {
    let mut ws = Ws::new();
    ws.put("a.txt", "one\ntwo\nthree\n");
    let out = ws.replace("a.txt", "2:two\n3:three", "2:TWO\n3:THREE", false);
    assert_ok(&out);
    assert_eq!(ws.get("a.txt"), "one\nTWO\nTHREE\n");
    assert!(out.text.contains("matched with N: prefixes stripped"), "{}", out.text);
}

#[test]
fn unicode_punctuation_is_normalised_last() {
    let mut ws = Ws::new();
    ws.put("a.md", "He said “hi” — twice…\nend\n");
    let out = ws.replace("a.md", "He said \"hi\" - twice...", "He said hello.", false);
    assert_ok(&out);
    assert_eq!(ws.get("a.md"), "He said hello.\nend\n");
    assert!(
        out.text.contains("matched with unicode punctuation normalised"),
        "{}",
        out.text
    );
}

#[test]
fn fuzzy_stages_also_require_a_unique_match() {
    let mut ws = Ws::new();
    ws.put("a.txt", "  x\nmid\n    x\n");
    let out = ws.replace("a.txt", "x", "y", false);
    // Exact substring "x" occurs twice → ambiguous at the first stage.
    assert_err(&out, "ambiguous");
    let out = ws.replace("a.txt", "        x", "        y", false);
    assert_err(&out, "ambiguous");
    assert!(out.text.contains("(lines 1, 3)"), "{}", out.text);
}

#[test]
fn no_match_and_empty_old_string_fail() {
    let mut ws = Ws::new();
    ws.put("a.txt", "one\n");
    let out = ws.replace("a.txt", "zzz", "y", false);
    assert_err(&out, "no_match");
    assert_eq!(
        out.text,
        "Error[no_match] a.txt: old_string not found; re-read the region and copy it exactly."
    );
    assert_err(&ws.replace("a.txt", "", "y", false), "no_match");
    assert_eq!(ws.get("a.txt"), "one\n");
    assert_err(&ws.replace("missing.txt", "a", "b", false), "file_not_found");
}

#[test]
fn identical_replacement_is_no_change() {
    let mut ws = Ws::new();
    ws.put("a.txt", "one\n");
    let out = ws.replace("a.txt", "one", "one", false);
    assert_eq!(out.status, Status::NoChange);
    ws.replace("a.txt", "one", "one", false);
    assert_err(&ws.replace("a.txt", "one", "one", false), "no_change");
}

#[test]
fn replace_preserves_crlf_and_bom_and_records_a_version() {
    let mut ws = Ws::new();
    ws.put_bytes("w.txt", b"\xEF\xBB\xBFa\r\nb\r\n");
    let out = ws.replace("w.txt", "b", "B\nC", false);
    assert_ok(&out);
    assert_eq!(ws.get_bytes("w.txt"), b"\xEF\xBB\xBFa\r\nB\r\nC\r\n");
    // The result tag is usable by LinePatch right away (written lines are seen).
    let tag = ws.current_tag("w.txt");
    assert_ok(&ws.edit(&format!("[w.txt#{tag}]\nPUT 2.=2:\n+bee\n")));
}

#[test]
fn replace_refuses_protected_files() {
    let mut ws = Ws::new();
    ws.put("package-lock.json", "{}\n");
    assert_err(&ws.replace("package-lock.json", "{}", "[]", false), "protected");
}
