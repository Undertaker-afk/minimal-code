//! Tag resolution, remapping and each refusal reason, seen-line reveal, atomicity, boundary echo.

mod common;

use common::{Ws, assert_err, assert_ok, numbered};
use mc_core::PathKey;

// --- Tags ------------------------------------------------------------------------------------------------------

#[test]
fn missing_and_placeholder_tags_answer_with_the_current_tag() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(2));
    let out = ws.edit("[a.txt]\nPUT 1.=1:\n+x\n");
    assert_err(&out, "missing_tag");
    let cur = ws.current_tag("a.txt");
    assert_eq!(
        out.text,
        format!("Error[missing_tag] a.txt: header needs its tag, e.g. [a.txt#{cur}].")
    );
    let out = ws.edit("[a.txt#TAG]\nPUT 1.=1:\n+x\n");
    assert_err(&out, "missing_tag");
}

#[test]
fn unknown_tag_shows_anchored_context_which_then_counts_as_seen() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(10));
    let out = ws.edit("[a.txt#0BAD]\nPUT 5.=5:\n+x\n");
    assert_err(&out, "unknown_tag");
    let cur = ws.current_tag("a.txt");
    assert_eq!(
        out.text,
        format!(
            "Error[unknown_tag] #0BAD was never shown for a.txt; current is [a.txt#{cur}]:\n\
             2:l2\n3:l3\n4:l4\n5:l5\n6:l6\n7:l7\n8:l8"
        )
    );
    assert_ok(&ws.edit(&format!("[a.txt#{cur}]\nPUT 5.=5:\n+x\n")));
}

#[test]
fn a_tag_of_another_file_is_classified() {
    let mut ws = Ws::new();
    ws.put("a.txt", "aaa\n");
    ws.put("b.txt", "bbb\n");
    let ta = ws.read("a.txt");
    let _ = ws.read("b.txt");
    let out = ws.edit_known(&format!("[b.txt#{ta}]\nPUT 1.=1:\n+x\n"), &["a.txt"]);
    assert_err(&out, "other_file_tag");
    let tb = ws.current_tag("b.txt");
    assert_eq!(
        out.text,
        format!("Error[other_file_tag] #{ta} belongs to a.txt; this file is [b.txt#{tb}].")
    );
}

// --- Remapping ---------------------------------------------------------------------------------------------------

#[test]
fn an_older_tag_remaps_through_an_external_change() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(10));
    let old = ws.read("a.txt");
    // External edit: three lines inserted at the top.
    ws.put("a.txt", &format!("x1\nx2\nx3\n{}", numbered(10)));
    let out = ws.edit(&format!("[a.txt#{old}]\nPUT 5.=6:\n+five\n+six\nPUT >$:\n+end\n"));
    assert_ok(&out);
    assert_eq!(
        ws.get("a.txt"),
        "x1\nx2\nx3\nl1\nl2\nl3\nl4\nfive\nsix\nl7\nl8\nl9\nl10\nend\n"
    );
    assert!(
        out.text
            .contains(&format!("Warnings:\nremapped from #{old} (+3 lines)")),
        "{}",
        out.text
    );
    assert_eq!(out.ledger.remapped_ops, 2);
}

#[test]
fn remapped_edits_chain_through_several_versions_including_our_own() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(8));
    let old = ws.read("a.txt");
    assert_ok(&ws.edit(&format!("[a.txt#{old}]\nPUT <1:\n+top\n")));
    ws.put("a.txt", &format!("{}more\n", ws.get("a.txt")));
    let out = ws.edit(&format!("[a.txt#{old}]\nPUT 8.=8:\n+eight\n"));
    assert_ok(&out);
    assert_eq!(ws.get("a.txt"), "top\nl1\nl2\nl3\nl4\nl5\nl6\nl7\neight\nmore\n");
}

#[test]
fn stale_when_a_touched_line_changed() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(10));
    let old = ws.read("a.txt");
    ws.put("a.txt", &numbered(10).replace("l5\n", "L5\n"));
    let out = ws.edit(&format!("[a.txt#{old}]\nPUT 4.=6:\n+x\n"));
    assert_err(&out, "stale");
    let cur = ws.current_tag("a.txt");
    assert_eq!(
        out.text,
        format!(
            "Error[stale] a.txt: lines 4-6 changed after #{old}. Current [a.txt#{cur}]:\n\
             1:l1\n2:l2\n3:l3\n4:l4\n5:L5\n6:l6\n7:l7\n8:l8\n9:l9\nResend against #{cur}."
        )
    );
    assert_eq!(ws.get("a.txt"), numbered(10).replace("l5\n", "L5\n"));
    // The evidence counts as seen: the same edit against the current tag goes through.
    assert_ok(&ws.edit(&format!("[a.txt#{cur}]\nPUT 4.=6:\n+x\n")));
}

#[test]
fn stale_when_something_was_inserted_into_the_gap() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(6));
    let old = ws.read("a.txt");
    ws.put("a.txt", &numbered(6).replace("l3\n", "l3\nnew\n"));
    let out = ws.edit(&format!("[a.txt#{old}]\nPUT >3:\n+mine\n"));
    assert_err(&out, "stale");
    assert!(out.text.contains("lines 3-4 changed"), "{}", out.text);
}

#[test]
fn stale_when_a_range_is_no_longer_contiguous() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(6));
    let old = ws.read("a.txt");
    ws.put("a.txt", &numbered(6).replace("l3\n", "l3\nwedge\n"));
    let out = ws.edit(&format!("[a.txt#{old}]\nCUT 2.=5\n"));
    assert_err(&out, "stale");
}

#[test]
fn stale_when_the_enclosing_construct_changed() {
    let mut ws = Ws::new();
    let v1 = "fn alpha() {\n    let x = 1;\n    let y = 2;\n}\n";
    ws.put("lib.rs", v1);
    let old = ws.read("lib.rs");
    // The body lines are unchanged, but they now belong to another function.
    ws.put("lib.rs", "fn beta() {\n    let x = 1;\n    let y = 2;\n}\n");
    let out = ws.edit(&format!("[lib.rs#{old}]\nPUT 3.=3:\n+    let y = 3;\n"));
    assert_err(&out, "stale");
}

#[test]
fn stale_when_the_body_aims_at_the_authored_numbers() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(12));
    let old = ws.read("a.txt");
    ws.put("a.txt", &format!("x1\nx2\n{}", numbered(12)));
    // Numbers copied from an untagged current view (5-6 = l3, l4 now) but paired with the old tag.
    let out = ws.edit(&format!("[a.txt#{old}]\nPUT 5.=6:\n+l3\n+l4\n+inserted\n"));
    assert_err(&out, "stale");
    assert_eq!(ws.get("a.txt"), format!("x1\nx2\n{}", numbered(12)));
}

#[test]
fn stale_when_a_block_changed_shape() {
    let mut ws = Ws::new();
    ws.put("lib.rs", "fn a() {\n    one();\n}\n\nfn b() {}\n");
    let old = ws.read("lib.rs");
    ws.put("lib.rs", "fn a() {\n    one();\n    two();\n}\n\nfn b() {}\n");
    let out = ws.edit(&format!("[lib.rs#{old}]\nPUT 1*:\n+fn a() {{}}\n"));
    assert_err(&out, "stale");
}

#[test]
fn remapped_edit_that_breaks_parsing_is_refused_and_a_direct_one_warns() {
    let mut ws = Ws::new();
    ws.put("lib.rs", "fn a() {}\n\nfn b() {}\n");
    let old = ws.read("lib.rs");
    ws.put("lib.rs", "// header\nfn a() {}\n\nfn b() {}\n");
    let out = ws.edit(&format!("[lib.rs#{old}]\nPUT 3.=3:\n+fn b( {{}}\n"));
    assert_err(&out, "stale");
    assert_eq!(ws.get("lib.rs"), "// header\nfn a() {}\n\nfn b() {}\n");

    let cur = ws.read("lib.rs");
    let out = ws.edit(&format!("[lib.rs#{cur}]\nPUT 4.=4:\n+fn b( {{}}\n"));
    assert_ok(&out);
    assert!(
        out.text.contains("Warnings:\nparse error introduced at 4:"),
        "{}",
        out.text
    );
}

#[test]
fn rem_with_an_old_tag_is_stale() {
    let mut ws = Ws::new();
    ws.put("a.txt", "a\n");
    let old = ws.read("a.txt");
    ws.put("a.txt", "a\nb\n");
    let out = ws.edit(&format!("[a.txt#{old}]\nREM\n"));
    assert_err(&out, "stale");
    assert!(ws.exists("a.txt"));
}

// --- Seen lines --------------------------------------------------------------------------------------------------

#[test]
fn unseen_lines_are_revealed_and_an_identical_resend_succeeds() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(30));
    let t = ws.read_ranges("a.txt", &[(1, 10)]);
    let patch = format!("[a.txt#{t}]\nPUT 9.=12:\n+x\nPUT >20:\n+y\n");
    let out = ws.edit(&patch);
    assert_err(&out, "unseen");
    assert_eq!(
        out.text,
        format!(
            "Error[unseen] a.txt#{t}: lines 11-12, 20 were not shown to you. Now shown:\n\
             11:l11\n12:l12\n…\n20:l20\nResend if still correct."
        )
    );
    assert_eq!(out.ledger.revealed_lines, 3);
    assert_eq!(ws.get("a.txt"), numbered(30));
    let again = ws.edit(&patch);
    assert_ok(&again);
}

#[test]
fn unseen_lines_of_every_file_are_revealed_in_one_rejection() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(10));
    ws.put("b.txt", &numbered(10));
    let ta = ws.read_ranges("a.txt", &[(1, 2)]);
    let tb = ws.read_ranges("b.txt", &[(1, 2)]);
    let patch = format!("[a.txt#{ta}]\nPUT 5.=5:\n+x\n[b.txt#{tb}]\nPUT 7.=7:\n+y\n");
    let out = ws.edit(&patch);
    assert_eq!(out.errors.len(), 2, "{}", out.text);
    assert!(out.errors.iter().all(|e| e.kind.as_str() == "unseen"));
    assert_ok(&ws.edit(&patch));
    assert_eq!(ws.get("a.txt"), numbered(10).replace("l5\n", "x\n"));
    assert_eq!(ws.get("b.txt"), numbered(10).replace("l7\n", "y\n"));
}

#[test]
fn forgotten_lines_are_unseen_again() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(5));
    let t = ws.read("a.txt");
    let key = PathKey("a.txt".into());
    let id = ws.store.current(&key).unwrap().id;
    ws.store.forget(&key, id).unwrap();
    let out = ws.edit(&format!("[a.txt#{t}]\nPUT 2.=2:\n+x\n"));
    assert_err(&out, "unseen");
}

#[test]
fn gap_neighbours_must_be_seen() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(5));
    let t = ws.read_ranges("a.txt", &[(1, 2)]);
    assert_err(&ws.edit(&format!("[a.txt#{t}]\nPUT >$:\n+x\n")), "unseen");
    assert_ok(&ws.edit(&format!("[a.txt#{t}]\nPUT >2:\n+x\n")));
}

#[test]
fn seen_enforcement_can_be_disabled() {
    let mut ws = Ws::new();
    ws.options.enforce_seen = false;
    ws.put("a.txt", &numbered(5));
    let t = ws.read_ranges("a.txt", &[(1, 1)]);
    assert_ok(&ws.edit(&format!("[a.txt#{t}]\nPUT 4.=4:\n+x\n")));
}

// --- Atomicity ---------------------------------------------------------------------------------------------------

#[test]
fn a_failing_section_writes_nothing_and_all_failures_are_reported() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(3));
    ws.put("b.txt", &numbered(3));
    let ta = ws.read("a.txt");
    let tb = ws.read("b.txt");
    let out = ws.edit(&format!(
        "[a.txt#{ta}]\nPUT 1.=1:\n+changed\n[b.txt#{tb}]\nPUT 9.=9:\n+x\n[c.txt#ABCD]\nPUT 1.=1:\n+y\n"
    ));
    assert_eq!(out.errors.len(), 2, "{}", out.text);
    assert_err(&out, "out_of_range");
    assert_err(&out, "file_not_found");
    assert_eq!(ws.get("a.txt"), numbered(3));
    assert!(out.written.is_empty());
}

#[test]
fn a_failing_write_rolls_back_earlier_writes() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(3));
    ws.put("blocker", "i am a file\n");
    let ta = ws.read("a.txt");
    // The second write needs `blocker/` to be a directory, so it fails after a.txt was written.
    let out = ws.edit(&format!(
        "[a.txt#{ta}]\nPUT 1.=1:\n+changed\n[blocker/x.txt#NEW]\nPUT >$:\n+x\n"
    ));
    assert_err(&out, "write_failed");
    assert!(
        out.text.starts_with("Error[write_failed] blocker/x.txt: "),
        "{}",
        out.text
    );
    assert!(out.text.ends_with("; nothing written."), "{}", out.text);
    assert_eq!(ws.get("a.txt"), numbered(3));
}

// --- Boundary echo -----------------------------------------------------------------------------------------------

#[test]
fn an_echo_of_the_line_above_is_trimmed() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(5));
    let t = ws.read("a.txt");
    let out = ws.edit(&format!("[a.txt#{t}]\nPUT 3.=4:\n+l2\n+three\n"));
    assert_ok(&out);
    assert_eq!(ws.get("a.txt"), "l1\nl2\nthree\nl5\n");
    assert!(
        out.text.ends_with("Warnings:\ndropped echoed line 2 above PUT 3.=4"),
        "{}",
        out.text
    );
}

#[test]
fn an_echo_of_the_line_below_is_trimmed() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(5));
    let t = ws.read("a.txt");
    let out = ws.edit(&format!("[a.txt#{t}]\nPUT 2.=3:\n+two\n+l4\n"));
    assert_ok(&out);
    assert_eq!(ws.get("a.txt"), "l1\ntwo\nl4\nl5\n");
    assert!(
        out.text.ends_with("Warnings:\ndropped echoed line 4 below PUT 2.=3"),
        "{}",
        out.text
    );
}

#[test]
fn inexact_or_whole_body_echoes_are_applied_literally_with_a_warning() {
    let mut ws = Ws::new();
    ws.put("a.txt", "fn x() {\n    a;\n}\n");
    let t = ws.read("a.txt");
    let out = ws.edit(&format!("[a.txt#{t}]\nPUT 2.=2:\n+fn x() {{ \n+    b;\n"));
    assert_ok(&out);
    assert_eq!(ws.get("a.txt"), "fn x() {\nfn x() { \n    b;\n}\n");
    assert!(
        out.text.contains("kept row restating line 1 above PUT 2.=2"),
        "{}",
        out.text
    );

    ws.put("b.txt", &numbered(3));
    let t = ws.read("b.txt");
    let out = ws.edit(&format!("[b.txt#{t}]\nPUT 2.=2:\n+l1\n"));
    assert_ok(&out);
    assert_eq!(ws.get("b.txt"), "l1\nl1\nl3\n");
    assert!(
        out.text.contains("kept row restating line 1 above PUT 2.=2"),
        "{}",
        out.text
    );
}

#[test]
fn neighbours_inside_another_range_are_not_echoes() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(5));
    let t = ws.read("a.txt");
    let out = ws.edit(&format!("[a.txt#{t}]\nCUT 2.=2\nPUT 3.=3:\n+l2\n"));
    assert_ok(&out);
    assert_eq!(ws.get("a.txt"), "l1\nl2\nl4\nl5\n");
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
}
