//! Every op on temp workspaces, with exact result text where the shape matters.

mod common;

use common::{Ws, assert_err, assert_ok, numbered};
use mc_edit::{FileChange, Status};

#[test]
fn put_range_replaces_and_previews_current_numbering() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(6));
    let t = ws.read("a.txt");
    let out = ws.edit(&format!("[a.txt#{t}]\nPUT 3.=4:\n+X\n"));
    assert_ok(&out);
    assert_eq!(ws.get("a.txt"), "l1\nl2\nX\nl5\nl6\n");
    let new = ws.current_tag("a.txt");
    assert_eq!(out.text, format!("[a.txt#{new}] ok\n2:l2\n3:X\n4:l5"));
    assert_eq!(out.written.len(), 1);
    assert_eq!(out.written[0].change, FileChange::Modified);
    assert_eq!(out.written[0].tag, Some(new));
}

#[test]
fn put_gaps_head_before_after_and_eof() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(3));
    let t = ws.read("a.txt");
    let out = ws.edit(&format!(
        "[a.txt#{t}]\nPUT <1:\n+head\nPUT <2:\n+before2\nPUT >2:\n+after2\nPUT >$:\n+tail\n"
    ));
    assert_ok(&out);
    assert_eq!(ws.get("a.txt"), "head\nl1\nbefore2\nl2\nafter2\nl3\ntail\n");
}

#[test]
fn several_inserts_into_one_gap_keep_authored_order() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(2));
    let t = ws.read("a.txt");
    let out = ws.edit(&format!("[a.txt#{t}]\nPUT >1:\n+x\nPUT <2:\n+y\nPUT >1:\n+z\n"));
    assert_ok(&out);
    assert_eq!(ws.get("a.txt"), "l1\nx\ny\nz\nl2\n");
}

#[test]
fn insert_after_a_line_inside_a_replaced_range_lands_after_the_replacement() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(5));
    let t = ws.read("a.txt");
    let out = ws.edit(&format!("[a.txt#{t}]\nPUT 2.=4:\n+R\nPUT >3:\n+after\n"));
    assert_ok(&out);
    assert_eq!(ws.get("a.txt"), "l1\nR\nafter\nl5\n");
}

#[test]
fn cut_deletes_and_preview_shows_the_seam() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(5));
    let t = ws.read("a.txt");
    let out = ws.edit(&format!("[a.txt#{t}]\nCUT 2.=3\n"));
    assert_ok(&out);
    assert_eq!(ws.get("a.txt"), "l1\nl4\nl5\n");
    let new = ws.current_tag("a.txt");
    assert_eq!(out.text, format!("[a.txt#{new}] ok\n1:l1\n2:l4"));
}

#[test]
fn coordinates_refer_to_the_tagged_snapshot_across_merged_sections() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(6));
    let t = ws.read("a.txt");
    let out = ws.edit(&format!(
        "[a.txt#{t}]\nPUT <1:\n+new0\n+new00\n[a.txt#{t}]\nPUT 5.=5:\n+five\nCUT 1.=1\n"
    ));
    assert_ok(&out);
    assert_eq!(ws.get("a.txt"), "new0\nnew00\nl2\nl3\nl4\nfive\nl6\n");
    assert_eq!(out.files.len(), 1);
}

#[test]
fn long_added_runs_collapse_in_the_preview() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(2));
    let t = ws.read("a.txt");
    let body: String = (1..=8).map(|i| format!("+n{i}\n")).collect();
    let out = ws.edit(&format!("[a.txt#{t}]\nPUT >1:\n{body}"));
    assert_ok(&out);
    let new = ws.current_tag("a.txt");
    assert_eq!(
        out.text,
        format!("[a.txt#{new}] ok\n1:l1\n2:n1\n3:n2\n…\n8:n7\n9:n8\n10:l2")
    );
}

const RUST: &str = "fn a() {\n    let x = 1;\n}\n\nfn b() {\n    let y = 2;\n}\n";

#[test]
fn block_ops_resolve_through_tree_sitter() {
    let mut ws = Ws::new();
    ws.put("lib.rs", RUST);
    let t = ws.read("lib.rs");
    let out = ws.edit(&format!("[lib.rs#{t}]\nPUT 5*:\n+fn b() -> u8 {{\n+    2\n+}}\n"));
    assert_ok(&out);
    assert_eq!(
        ws.get("lib.rs"),
        "fn a() {\n    let x = 1;\n}\n\nfn b() -> u8 {\n    2\n}\n"
    );

    let t = ws.read("lib.rs");
    let out = ws.edit(&format!("[lib.rs#{t}]\nCUT 1*\nPUT >5*:\n+\n+fn c() {{}}\n"));
    assert_ok(&out);
    assert_eq!(ws.get("lib.rs"), "\nfn b() -> u8 {\n    2\n}\n\nfn c() {}\n");
}

#[test]
fn block_op_on_a_line_that_opens_no_block_is_refused() {
    let mut ws = Ws::new();
    ws.put("lib.rs", RUST);
    let t = ws.read("lib.rs");
    let out = ws.edit(&format!("[lib.rs#{t}]\nPUT 2*:\n+x\n"));
    assert_err(&out, "no_block");
    assert_eq!(
        out.text,
        format!("Error[no_block] lib.rs#{t}: line 2 opens no multi-line block; use a range.")
    );
    assert_eq!(ws.get("lib.rs"), RUST);
}

#[test]
fn named_register_moves_lines_within_a_file() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(6));
    let t = ws.read("a.txt");
    let out = ws.edit(&format!("[a.txt#{t}]\nPUT <2 @m\nCUT 5.=6 @m\n"));
    assert_ok(&out);
    assert_eq!(ws.get("a.txt"), "l1\nl5\nl6\nl2\nl3\nl4\n");
    assert_eq!(
        ws.store.register("m"),
        Some(["l5".to_owned(), "l6".to_owned()].as_slice())
    );
}

#[test]
fn registers_work_across_sections_and_files_and_persist() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(4));
    ws.put("b.txt", "b1\nb2\n");
    let ta = ws.read("a.txt");
    let tb = ws.read("b.txt");
    let out = ws.edit(&format!(
        "[a.txt#{ta}]\nCUT 2.=3 @f\nCUT 4.=4\n[b.txt#{tb}]\nPUT >1 @f\nPUT >$\n"
    ));
    assert_ok(&out);
    assert_eq!(ws.get("a.txt"), "l1\n");
    assert_eq!(ws.get("b.txt"), "b1\nl2\nl3\nb2\nl4\n");
    assert_eq!(out.files.len(), 2);

    // The named register outlives the call; the anonymous one does not.
    let tb = ws.read("b.txt");
    let out = ws.edit(&format!("[b.txt#{tb}]\nPUT <1 @f\n"));
    assert_ok(&out);
    assert!(ws.get("b.txt").starts_with("l2\nl3\nb1\n"));
    let tb = ws.read("b.txt");
    let out = ws.edit(&format!("[b.txt#{tb}]\nPUT <1\n"));
    assert_err(&out, "register");
    assert_eq!(
        out.text,
        "Error[register] the anonymous register is empty; CUT into it first."
    );
}

#[test]
fn paste_over_a_range_replaces_it() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(4));
    let t = ws.read("a.txt");
    let out = ws.edit(&format!("[a.txt#{t}]\nCUT 1.=1 @x\nPUT 4.=4 @x\n"));
    assert_ok(&out);
    assert_eq!(ws.get("a.txt"), "l2\nl3\nl1\n");
}

#[test]
fn named_registers_are_published_only_after_writes_land() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(4));
    let t = ws.read("a.txt");
    let out = ws.edit(&format!("[a.txt#{t}]\nCUT 1.=1 @keep\nPUT 9.=9:\n+x\n"));
    assert_err(&out, "out_of_range");
    assert!(ws.store.register("keep").is_none());
    assert_eq!(ws.get("a.txt"), numbered(4));
}

#[test]
fn rem_deletes_the_file() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(2));
    let t = ws.read("a.txt");
    let out = ws.edit(&format!("[a.txt#{t}]\nREM\n"));
    assert_ok(&out);
    assert!(!ws.exists("a.txt"));
    assert_eq!(out.text, "[a.txt] removed");
    assert_eq!(out.written[0].change, FileChange::Removed);
}

#[test]
fn mv_writes_the_edited_file_to_dest_and_removes_the_source() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(3));
    let t = ws.read("a.txt");
    let out = ws.edit(&format!("[a.txt#{t}]\nPUT 2.=2:\n+two\nMV sub/b.txt\n"));
    assert_ok(&out);
    assert!(!ws.exists("a.txt"));
    assert_eq!(ws.get("sub/b.txt"), "l1\ntwo\nl3\n");
    let new = ws.current_tag("sub/b.txt");
    assert!(
        out.text
            .starts_with(&format!("[sub/b.txt#{new}] ok · moved from a.txt\n")),
        "{}",
        out.text
    );

    ws.put("c.txt", "c\n");
    ws.put("d.txt", "d\n");
    let t = ws.read("c.txt");
    let out = ws.edit(&format!("[c.txt#{t}]\nMV d.txt\n"));
    assert_err(&out, "exists");
    assert_eq!(
        out.text,
        "Error[exists] MV target d.txt already exists; pick a new path."
    );
    assert!(ws.exists("c.txt"));
}

#[test]
fn new_creates_a_file_and_refuses_an_existing_one() {
    let mut ws = Ws::new();
    let out = ws.edit("[src/new.rs#NEW]\nPUT >$:\n+fn main() {}\n");
    assert_ok(&out);
    assert_eq!(ws.get("src/new.rs"), "fn main() {}\n");
    let tag = ws.current_tag("src/new.rs");
    assert_eq!(out.text, format!("[src/new.rs#{tag}] created · 1 lines"));
    assert_eq!(out.written[0].change, FileChange::Created);
    // Every created line counts as seen: an edit against the new tag needs no read.
    let out = ws.edit(&format!("[src/new.rs#{tag}]\nPUT 1.=1:\n+fn main() {{ run() }}\n"));
    assert_ok(&out);

    let out = ws.edit("[src/new.rs#NEW]\nPUT >$:\n+x\n");
    assert_err(&out, "exists");
    let cur = ws.current_tag("src/new.rs");
    assert_eq!(
        out.text,
        format!("Error[exists] src/new.rs already exists as [src/new.rs#{cur}]; edit it against that tag.")
    );
}

#[test]
fn new_rejects_line_addressed_ops() {
    let mut ws = Ws::new();
    let out = ws.edit("[n.txt#NEW]\nPUT 1.=1:\n+x\n");
    assert_err(&out, "out_of_range");
    assert_eq!(
        out.text,
        "Error[out_of_range] n.txt#NEW has 0 lines; PUT 1.=1: is outside it."
    );
    assert!(!ws.exists("n.txt"));
}

#[test]
fn out_of_range_names_the_line_count_and_op() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(3));
    let t = ws.read("a.txt");
    let out = ws.edit(&format!("[a.txt#{t}]\nPUT 3.=4:\n+x\nPUT >7:\n+y\n"));
    assert_err(&out, "out_of_range");
    assert_eq!(
        out.text,
        format!(
            "Error[out_of_range] a.txt#{t} has 3 lines; PUT 3.=4: is outside it.\n\
             Error[out_of_range] a.txt#{t} has 3 lines; PUT >7: is outside it."
        )
    );
}

#[test]
fn overlapping_ranges_are_rejected_and_repeats_coalesce() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(6));
    let t = ws.read("a.txt");
    let out = ws.edit(&format!("[a.txt#{t}]\nPUT 2.=4:\n+x\nCUT 4.=5\n"));
    assert_err(&out, "overlap");
    assert_eq!(
        out.text,
        "Error[overlap] PUT 2.=4: overlaps CUT 4.=5; merge them into one op."
    );
    assert_eq!(ws.get("a.txt"), numbered(6));

    let out = ws.edit(&format!("[a.txt#{t}]\nPUT 2.=3:\n+first\nPUT 2.=3:\n+second\n"));
    assert_ok(&out);
    assert_eq!(ws.get("a.txt"), "l1\nsecond\nl4\nl5\nl6\n");
    assert!(
        out.text
            .ends_with("Warnings:\ncoalesced repeated PUT 2.=3:; kept the later body"),
        "{}",
        out.text
    );
}

#[test]
fn json_wire_and_envelope_are_accepted() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(2));
    let t = ws.read("a.txt");
    let args = format!("{{\"input\": \"*** Begin Patch\\n[a.txt#{t}]\\nPUT 1.=1:\\n+one\\n*** End Patch\\n\"}}");
    let out = ws.edit_json(&args);
    assert_ok(&out);
    assert_eq!(ws.get("a.txt"), "one\nl2\n");

    let out = ws.edit_json("{\"nope\": 1}");
    assert_err(&out, "parse");
}

#[test]
fn parse_errors_reject_the_call_with_the_parser_messages() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(2));
    let t = ws.read("a.txt");
    let out = ws.edit(&format!("[a.txt#{t}]\nPUT 1.=1:\n-l1\n+one\n"));
    assert_err(&out, "parse");
    assert!(
        out.text.starts_with("Error[parse] line 3: body rows are final content"),
        "{}",
        out.text
    );
    assert_eq!(ws.get("a.txt"), numbered(2));
}

#[test]
fn lenient_recoveries_surface_as_warnings_and_ledger_entries() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(3));
    let t = ws.read("a.txt");
    let out = ws.edit(&format!(
        "```\n[./a.txt#{}]\nPUT 2-2:\n+two\n```\n",
        t.to_string().to_lowercase()
    ));
    assert_ok(&out);
    assert_eq!(ws.get("a.txt"), "l1\ntwo\nl3\n");
    assert!(out.text.contains("Warnings:\n"), "{}", out.text);
    assert!(
        out.text.contains("normalised \"PUT 2-2:\" → \"PUT 2.=2:\""),
        "{}",
        out.text
    );
    assert!(!out.ledger.recoveries.is_empty());
}

#[test]
fn no_change_is_a_diagnostic_then_an_error_on_the_third_repeat() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(3));
    let t = ws.read("a.txt");
    let patch = format!("[a.txt#{t}]\nPUT 2.=2:\n+l2\n");
    let first = ws.edit(&patch);
    assert_eq!(first.status, Status::NoChange);
    assert_eq!(
        first.text,
        "No change: the a.txt section leaves the file identical; nothing written."
    );
    assert_eq!(ws.edit(&patch).status, Status::NoChange);
    let third = ws.edit(&patch);
    assert_err(&third, "no_change");
    assert_eq!(
        third.text,
        "Error[no_change] third identical no-op on a.txt; re-read or change approach."
    );
}

#[test]
fn a_no_op_section_in_a_multi_section_call_rejects_the_batch() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(2));
    ws.put("b.txt", &numbered(2));
    let ta = ws.read("a.txt");
    let tb = ws.read("b.txt");
    let out = ws.edit(&format!(
        "[a.txt#{ta}]\nPUT 1.=1:\n+changed\n[b.txt#{tb}]\nPUT 1.=1:\n+l1\n"
    ));
    assert_err(&out, "no_change");
    assert_eq!(
        out.text,
        "No change: the b.txt section leaves the file identical; nothing written."
    );
    assert_eq!(ws.get("a.txt"), numbered(2));
}

#[test]
fn file_without_final_newline_keeps_it_unless_append_ends_with_blank_row() {
    let mut ws = Ws::new();
    ws.put("a.txt", "a\nb");
    let t = ws.read("a.txt");
    assert_ok(&ws.edit(&format!("[a.txt#{t}]\nPUT >$:\n+c\n")));
    assert_eq!(ws.get("a.txt"), "a\nb\nc");
    let t = ws.read("a.txt");
    assert_ok(&ws.edit(&format!("[a.txt#{t}]\nPUT >$:\n+d\n+\n")));
    assert_eq!(ws.get("a.txt"), "a\nb\nc\nd\n");
    let t = ws.read("a.txt");
    assert_ok(&ws.edit(&format!("[a.txt#{t}]\nPUT 1.=1:\n+A\n")));
    assert_eq!(ws.get("a.txt"), "A\nb\nc\nd\n");
}

#[test]
fn crlf_and_bom_are_preserved_and_the_header_says_crlf() {
    let mut ws = Ws::new();
    ws.put_bytes("w.txt", b"\xEF\xBB\xBFone\r\ntwo\r\nthree\r\n");
    let t = ws.read("w.txt");
    let out = ws.edit(&format!("[w.txt#{t}]\nPUT 2.=2:\n+TWO\n+2b\n"));
    assert_ok(&out);
    assert_eq!(ws.get_bytes("w.txt"), b"\xEF\xBB\xBFone\r\nTWO\r\n2b\r\nthree\r\n");
    let new = ws.current_tag("w.txt");
    assert!(
        out.text.starts_with(&format!("[w.txt#{new} crlf] ok\n")),
        "{}",
        out.text
    );
}

#[test]
fn deleting_every_line_leaves_an_empty_file() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(2));
    let t = ws.read("a.txt");
    assert_ok(&ws.edit(&format!("[a.txt#{t}]\nCUT 1.=2\n")));
    assert_eq!(ws.get("a.txt"), "");
}

#[test]
fn file_not_found_suggests_a_unique_suffix_match() {
    let mut ws = Ws::new();
    ws.put("src/deep/lib.rs", "x\n");
    let out = ws.edit("[lib.rs#ABCD]\nPUT 1.=1:\n+y\n");
    assert_err(&out, "file_not_found");
    assert_eq!(
        out.text,
        "Error[file_not_found] lib.rs (did you mean src/deep/lib.rs?). New files: write."
    );
}

#[test]
fn protected_and_generated_files_are_refused() {
    let mut ws = Ws::new();
    ws.put(".git/config", "x\n");
    let out = ws.edit("[.git/config#ABCD]\nPUT 1.=1:\n+y\n");
    assert_err(&out, "protected");
    assert!(
        out.text
            .starts_with("Error[protected] .git/config is git repository internals"),
        "{}",
        out.text
    );

    ws.put("Cargo.lock", "x\n");
    let out = ws.edit("[Cargo.lock#ABCD]\nPUT 1.=1:\n+y\n");
    assert_err(&out, "protected");
    assert_eq!(
        out.text,
        "Error[protected] Cargo.lock is a generated lockfile; edit its source instead."
    );

    ws.put("gen.rs", "// @generated by build.rs\nfn x() {}\n");
    let t = ws.read("gen.rs");
    let out = ws.edit(&format!("[gen.rs#{t}]\nPUT 2.=2:\n+fn y() {{}}\n"));
    assert_err(&out, "protected");
    assert_eq!(ws.get("gen.rs"), "// @generated by build.rs\nfn x() {}\n");

    let out = ws.edit("[../outside.txt#NEW]\nPUT >$:\n+x\n");
    assert_err(&out, "protected");
}

#[test]
fn preview_rows_and_written_lines_are_seen_in_the_new_version() {
    let mut ws = Ws::new();
    ws.put("a.txt", &numbered(20));
    let t = ws.read_ranges("a.txt", &[(1, 5)]);
    let out = ws.edit(&format!("[a.txt#{t}]\nPUT 3.=3:\n+three\n"));
    assert_ok(&out);
    let new = ws.current_tag("a.txt");
    // Line 1 was seen before (carried), 4 was a preview row, 3 was written.
    assert_ok(&ws.edit(&format!("[a.txt#{new}]\nPUT 1.=1:\n+one\n")));
    let new = ws.current_tag("a.txt");
    assert_ok(&ws.edit(&format!("[a.txt#{new}]\nPUT 3.=4:\n+3\n+4\n")));
    let new = ws.current_tag("a.txt");
    // Line 15 was never shown.
    let out = ws.edit(&format!("[a.txt#{new}]\nPUT 15.=15:\n+x\n"));
    assert_err(&out, "unseen");
}
