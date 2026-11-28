//! Grammar, recoveries (§7.3.4) and rejections (Appendix C) of the LinePatch parser.

use mc_core::Tag;
use mc_patch::{Loc, Op, ParseErrorKind, Patch, Reg, TagRef, WarningKind, parse};

fn ok(input: &str) -> Patch {
    let p = parse(input);
    assert!(p.is_ok(), "unexpected errors for {input:?}: {:?}", p.errors);
    p
}

fn ops(input: &str) -> Vec<Op> {
    ok(input)
        .sections
        .iter()
        .flat_map(|s| s.ops.iter().map(|o| o.node.clone()))
        .collect()
}

fn warnings(p: &Patch) -> Vec<String> {
    p.all_warnings().map(|w| w.text.clone()).collect()
}

fn errors(input: &str) -> Vec<String> {
    parse(input).errors.into_iter().map(|e| e.message).collect()
}

fn one_op(input: &str) -> Op {
    let v = ops(input);
    assert_eq!(v.len(), 1, "{v:?}");
    v.into_iter().next().unwrap()
}

fn put(loc: Loc, rows: &[&str]) -> Op {
    Op::Put {
        loc,
        body: rows.iter().map(|s| s.to_string()).collect(),
    }
}

fn named(n: &str) -> Reg {
    Reg::Named(n.to_string())
}

fn generic(k: u32, got: &str) -> String {
    format!("Error[parse] line {k}: {got:?} — expected PUT N.=M: · PUT <N: · PUT >N: · CUT N.=M · +row.")
}

// ---------------------------------------------------------------- core grammar

#[test]
fn put_range() {
    let p = ok("[src/lib.rs#7C1E]\nPUT 120.=134:\n+a\n+b\n");
    assert_eq!(p.sections.len(), 1);
    let s = &p.sections[0];
    assert_eq!(s.path, "src/lib.rs");
    assert_eq!(s.tag, TagRef::Hex(Tag(0x7C1E)));
    assert_eq!(s.ops[0].node, put(Loc::Range(120, 134), &["a", "b"]));
    assert!(warnings(&p).is_empty());
}

#[test]
fn put_gaps() {
    assert_eq!(one_op("[a#0001]\nPUT <1:\n+x\n"), put(Loc::Before(1), &["x"]));
    assert_eq!(one_op("[a#0001]\nPUT >9:\n+x\n"), put(Loc::After(9), &["x"]));
    assert_eq!(one_op("[a#0001]\nPUT >$:\n+x\n"), put(Loc::Eof, &["x"]));
}

#[test]
fn cut_range() {
    assert_eq!(
        one_op("[a#0001]\nCUT 14.=16\n"),
        Op::Cut {
            loc: Loc::Range(14, 16),
            reg: None
        }
    );
    assert_eq!(
        one_op("[a#0001]\nCUT 4.=4 @f\n"),
        Op::Cut {
            loc: Loc::Range(4, 4),
            reg: Some(named("f"))
        }
    );
}

#[test]
fn block_forms() {
    assert_eq!(
        one_op("[a#0001]\nPUT 7*:\n+fn x() {}\n"),
        put(Loc::Block(7), &["fn x() {}"])
    );
    assert_eq!(
        one_op("[a#0001]\nPUT >7*:\n+fn y() {}\n"),
        put(Loc::AfterBlock(7), &["fn y() {}"])
    );
    assert_eq!(
        one_op("[a#0001]\nCUT 7*\n"),
        Op::Cut {
            loc: Loc::Block(7),
            reg: None
        }
    );
    assert_eq!(
        one_op("[a#0001]\nCUT 7* @blk_1\n"),
        Op::Cut {
            loc: Loc::Block(7),
            reg: Some(named("blk_1"))
        }
    );
}

#[test]
fn register_pastes() {
    let v = ops(concat!(
        "[a#0001]\n",
        "CUT 40.=90 @f\n",
        "PUT <12 @f\n",
        "PUT >3 @f\n",
        "PUT >$ @f\n",
        "PUT 5.=6 @f\n",
        "PUT 8* @my-reg\n",
        "CUT 100.=101\n",
        "PUT <1\n",
        "PUT >2\n",
        "PUT >$\n",
    ));
    assert_eq!(
        v,
        vec![
            Op::Cut {
                loc: Loc::Range(40, 90),
                reg: Some(named("f"))
            },
            Op::Paste {
                loc: Loc::Before(12),
                reg: named("f")
            },
            Op::Paste {
                loc: Loc::After(3),
                reg: named("f")
            },
            Op::Paste {
                loc: Loc::Eof,
                reg: named("f")
            },
            Op::Paste {
                loc: Loc::Range(5, 6),
                reg: named("f")
            },
            Op::Paste {
                loc: Loc::Block(8),
                reg: named("my-reg")
            },
            Op::Cut {
                loc: Loc::Range(100, 101),
                reg: None
            },
            Op::Paste {
                loc: Loc::Before(1),
                reg: Reg::Anon
            },
            Op::Paste {
                loc: Loc::After(2),
                reg: Reg::Anon
            },
            Op::Paste {
                loc: Loc::Eof,
                reg: Reg::Anon
            },
        ]
    );
}

#[test]
fn rem_and_mv() {
    assert_eq!(one_op("[old.rs#0001]\nREM\n"), Op::Rem);
    assert_eq!(
        one_op("[old.rs#0001]\nMV src/new.rs\n"),
        Op::Mv {
            dest: "src/new.rs".into()
        }
    );
    let p = ok("[old.rs#0001]\nMV ./src/new.rs\n");
    assert_eq!(warnings(&p), vec![r#"normalised "MV ./src/new.rs" → "MV src/new.rs""#]);
}

#[test]
fn rows_are_verbatim() {
    let op = one_op("[a#0001]\nPUT 1.=1:\n+\n+- x\n++x\n+  trailing  \n+\ttab\n");
    assert_eq!(op, put(Loc::Range(1, 1), &["", "- x", "+x", "  trailing  ", "\ttab"]));
}

#[test]
fn crlf_input() {
    let p = ok("[a#0001]\r\nPUT 1.=2:\r\n+x\r\n+y\r\nCUT 5.=5\r\n");
    let v: Vec<_> = p.sections[0].ops.iter().map(|o| o.node.clone()).collect();
    assert_eq!(
        v,
        vec![
            put(Loc::Range(1, 2), &["x", "y"]),
            Op::Cut {
                loc: Loc::Range(5, 5),
                reg: None
            }
        ]
    );
    assert!(warnings(&p).is_empty());
}

#[test]
fn envelope_optional() {
    let bare = "[a#0001]\nCUT 1.=1\n";
    let wrapped = "*** Begin Patch\n[a#0001]\nCUT 1.=1\n*** End Patch\n";
    let no_final_nl = "*** Begin Patch\n[a#0001]\nCUT 1.=1\n*** End Patch";
    for input in [
        bare,
        wrapped,
        no_final_nl,
        "[a#0001]\nCUT 1.=1",
        "[a#0001]\nCUT 1.=1\n\n\n  \n",
    ] {
        let p = ok(input);
        assert_eq!(p.sections.len(), 1, "{input:?}");
        assert!(warnings(&p).is_empty(), "{input:?}");
    }
}

#[test]
fn multi_section_and_same_path() {
    let p = ok("[a.rs#0001]\nCUT 1.=1\n\n[b.rs#00FF]\nPUT >$:\n+end\n[a.rs#0001]\nCUT 9.=9\n");
    let paths: Vec<_> = p.sections.iter().map(|s| s.path.as_str()).collect();
    assert_eq!(paths, ["a.rs", "b.rs", "a.rs"]);
    assert_eq!(
        p.sections[2].ops[0].node,
        Op::Cut {
            loc: Loc::Range(9, 9),
            reg: None
        }
    );
}

#[test]
fn tag_refs() {
    let tag = |h: &str| ok(&format!("{h}\nCUT 1.=1\n")).sections[0].tag.clone();
    assert_eq!(tag("[a.rs#NEW]"), TagRef::New);
    assert_eq!(tag("[a.rs]"), TagRef::Missing);
    assert_eq!(tag("[a.rs#]"), TagRef::Missing);
    assert_eq!(tag("[a.rs#TAG]"), TagRef::Placeholder("TAG".into()));
    assert_eq!(tag("[a.rs#12345]"), TagRef::Placeholder("12345".into()));
    assert_eq!(tag("[a#b.rs#ABCD]"), TagRef::Hex(Tag(0xABCD)));
    assert_eq!(ok("[a#b.rs#ABCD]\nCUT 1.=1\n").sections[0].path, "a#b.rs");
}

#[test]
fn canonical_display_round_trips() {
    for line in [
        "PUT 3.=5:",
        "PUT <1:",
        "PUT >9:",
        "PUT >$:",
        "PUT 4*:",
        "PUT >4*:",
        "CUT 3.=5",
        "CUT 4* @x",
        "PUT <2 @r",
        "PUT >$",
        "PUT 3.=4 @r",
        "REM",
        "MV b.rs",
    ] {
        let body = if line.ends_with(':') { "\n+x\n" } else { "\n" };
        let p = ok(&format!("[a#0001]\n{line}{body}"));
        assert!(warnings(&p).is_empty(), "{line}");
        assert_eq!(p.sections[0].ops[0].node.to_string(), line);
    }
}

#[test]
fn spans() {
    let input = "[a#0001]\nPUT 2.=3:\n+x\n+y\nCUT 9.=9\n";
    let p = ok(input);
    let put = &p.sections[0].ops[0];
    assert_eq!((put.span.start_line, put.span.end_line), (2, 4));
    assert_eq!(&input[put.span.start_byte..put.span.end_byte], "PUT 2.=3:\n+x\n+y");
    let cut = &p.sections[0].ops[1];
    assert_eq!(&input[cut.span.start_byte..cut.span.end_byte], "CUT 9.=9");
    assert_eq!(
        &input[p.sections[0].span.start_byte..p.sections[0].span.end_byte],
        "[a#0001]"
    );
}

// ---------------------------------------------------------------- recoveries

fn recovered(input: &str) -> (Vec<Op>, Vec<String>) {
    let p = ok(input);
    let v = p
        .sections
        .iter()
        .flat_map(|s| s.ops.iter().map(|o| o.node.clone()))
        .collect();
    (v, warnings(&p))
}

#[test]
fn fence_stripped() {
    let (v, w) = recovered("```patch\n[a#0001]\nCUT 1.=1\n```\n");
    assert_eq!(
        v,
        vec![Op::Cut {
            loc: Loc::Range(1, 1),
            reg: None
        }]
    );
    assert_eq!(w, vec!["stripped ``` fence"]);
    let p = parse("```\n*** Begin Patch\n[a#0001]\nPUT 1.=1:\n+x\n*** End Patch\n```");
    assert!(p.is_ok());
    assert_eq!(p.warnings.len(), 1);
    assert_eq!(p.warnings[0].kind, WarningKind::Fence);
    // The closing fence ends the body; it is not a row.
    let (v, _) = recovered("```\n[a#0001]\nPUT 1.=1:\n+x\n```\n");
    assert_eq!(v, vec![put(Loc::Range(1, 1), &["x"])]);
}

#[test]
fn fence_inside_unfenced_body_is_a_row() {
    let (v, w) = recovered("[README.md#0001]\nPUT 1.=1:\n+text\n```\n");
    assert_eq!(v, vec![put(Loc::Range(1, 1), &["text", "```"])]);
    assert_eq!(w, vec!["auto-prefixed 1 rows with +"]);
}

#[test]
fn missing_put() {
    let (v, w) = recovered("[a#0001]\n3.=5:\n+x\n");
    assert_eq!(v, vec![put(Loc::Range(3, 5), &["x"])]);
    assert_eq!(w, vec![r#"normalised "3.=5:" → "PUT 3.=5:""#]);
}

#[test]
fn range_spellings() {
    for (got, a, b) in [
        ("PUT 3.5:", 3, 5),
        ("PUT 3-5:", 3, 5),
        ("PUT 3..5:", 3, 5),
        ("PUT 3:=5:", 3, 5),
        ("PUT 3:", 3, 3),
        ("PUT  3.=5 :", 3, 5),
        ("PUT 120.120:", 120, 120),
    ] {
        let (v, w) = recovered(&format!("[a#0001]\n{got}\n+x\n"));
        assert_eq!(v, vec![put(Loc::Range(a, b), &["x"])], "{got}");
        assert_eq!(
            w,
            vec![format!("normalised \"{}\" → \"PUT {a}.={b}:\"", got.trim_end())],
            "{got}"
        );
    }
}

#[test]
fn cut_trailing_colon() {
    let (v, w) = recovered("[a#0001]\nCUT 3.=5:\n");
    assert_eq!(
        v,
        vec![Op::Cut {
            loc: Loc::Range(3, 5),
            reg: None
        }]
    );
    assert_eq!(w, vec![r#"normalised "CUT 3.=5:" → "CUT 3.=5""#]);
    let (v, _) = recovered("[a#0001]\nCUT 3-5\n");
    assert_eq!(
        v,
        vec![Op::Cut {
            loc: Loc::Range(3, 5),
            reg: None
        }]
    );
}

#[test]
fn empty_put_becomes_cut() {
    let (v, w) = recovered("[a#0001]\nPUT 3.=5:\nCUT 9.=9\n");
    assert_eq!(
        v,
        vec![
            Op::Cut {
                loc: Loc::Range(3, 5),
                reg: None
            },
            Op::Cut {
                loc: Loc::Range(9, 9),
                reg: None
            }
        ]
    );
    assert_eq!(w, vec!["empty PUT treated as CUT 3.=5"]);
    let (v, w) = recovered("[a#0001]\nPUT 7*:\n");
    assert_eq!(
        v,
        vec![Op::Cut {
            loc: Loc::Block(7),
            reg: None
        }]
    );
    assert_eq!(w, vec!["empty PUT treated as CUT 7*"]);
    let p = parse("[a#0001]\nPUT 3.=5:\n");
    assert_eq!(p.all_warnings().next().unwrap().kind, WarningKind::EmptyPut);
}

#[test]
fn bare_rows_auto_prefixed() {
    let (v, w) = recovered("[a#0001]\nPUT 3.=4:\nfoo();\n+bar();\n\tbaz();\n...\nCUT 9.=9\n");
    assert_eq!(
        v,
        vec![
            put(Loc::Range(3, 4), &["foo();", "bar();", "\tbaz();", "..."]),
            Op::Cut {
                loc: Loc::Range(9, 9),
                reg: None
            }
        ]
    );
    assert_eq!(w, vec!["auto-prefixed 3 rows with +"]);
}

#[test]
fn blank_lines() {
    // Inside a body, followed by more rows: a blank row (counted as auto-prefixed).
    let (v, w) = recovered("[a#0001]\nPUT 3.=4:\n+a\n\n+b\n");
    assert_eq!(v, vec![put(Loc::Range(3, 4), &["a", "", "b"])]);
    assert_eq!(w, vec!["auto-prefixed 1 rows with +"]);
    // Between ops, sections or at the end: ignored.
    let (v, w) = recovered("\n[a#0001]\n\nPUT 3.=4:\n+a\n\n\nCUT 8.=8\n\n[b#0002]\nCUT 1.=1\n\n");
    assert_eq!(v.len(), 3);
    assert_eq!(v[0], put(Loc::Range(3, 4), &["a"]));
    assert!(w.is_empty());
}

#[test]
fn elision_rows_dropped() {
    let (v, w) = recovered("[a#0001]\nPUT 3.=9:\n+a\n…\n+b\n");
    assert_eq!(v, vec![put(Loc::Range(3, 9), &["a", "b"])]);
    assert_eq!(w, vec!["dropped 1 copied elision rows (…)"]);
}

#[test]
fn colon_less_put_with_rows() {
    let (v, w) = recovered("[a#0001]\nPUT <5\n+x\n");
    assert_eq!(v, vec![put(Loc::Before(5), &["x"])]);
    assert_eq!(w, vec![r#"normalised "PUT <5" → "PUT <5:""#]);
    let (v, _) = recovered("[a#0001]\nPUT 3.=4\n\n+x\n");
    assert_eq!(v, vec![put(Loc::Range(3, 4), &["", "x"])]);
}

#[test]
fn header_normalisation() {
    for (h, canon) in [
        ("[./src/a.rs#7C1E]", "[src/a.rs#7C1E]"),
        ("[*** Update File: src/a.rs#7C1E]", "[src/a.rs#7C1E]"),
        ("[src/a.rs#7c1e]", "[src/a.rs#7C1E]"),
        ("[ src/a.rs # 7C1E ]", "[src/a.rs#7C1E]"),
        ("[src/a.rs#new]", "[src/a.rs#NEW]"),
    ] {
        let p = ok(&format!("{h}\nCUT 1.=1\n"));
        assert_eq!(p.sections[0].path, "src/a.rs", "{h}");
        assert_eq!(warnings(&p), vec![format!("normalised \"{h}\" → \"{canon}\"")], "{h}");
        assert_eq!(p.sections[0].warnings[0].kind, WarningKind::Normalised);
    }
}

#[test]
fn indented_op_line() {
    let (v, w) = recovered("[a#0001]\n  CUT 1.=1\n");
    assert_eq!(
        v,
        vec![Op::Cut {
            loc: Loc::Range(1, 1),
            reg: None
        }]
    );
    assert_eq!(w, vec![r#"normalised "  CUT 1.=1" → "CUT 1.=1""#]);
}

// ---------------------------------------------------------------- rejections

#[test]
fn diff_rows_rejected() {
    let msg = "Error[parse] line 4: body rows are final content — write +text; drop -/context rows.";
    assert_eq!(errors("[a#0001]\nPUT 3.=4:\n+new\n-old\n-older\n"), vec![msg]);
    assert_eq!(
        errors("[a#0001]\nPUT 3.=4:\n context\n"),
        vec!["Error[parse] line 3: body rows are final content — write +text; drop -/context rows."]
    );
    let p = parse("[a#0001]\nPUT 3.=4:\n-old\n");
    assert_eq!(p.errors[0].kind, ParseErrorKind::DiffRows);
    assert_eq!(p.errors[0].error_kind(), mc_core::ErrorKind::Parse);
    // Outside a body too.
    assert_eq!(
        errors("[a#0001]\n-old\n"),
        vec!["Error[parse] line 2: body rows are final content — write +text; drop -/context rows."]
    );
}

#[test]
fn read_rows_rejected() {
    assert_eq!(
        errors("[a#0001]\nPUT 120.=120:\n120:foo\n121:bar\n"),
        vec![r#"Error[parse] line 3: looks like a read row ("120:…"); body rows start with + and hold only new text."#]
    );
    let p = parse("[a#0001]\nPUT 1.=1:\n7:x\n");
    assert_eq!(p.errors[0].kind, ParseErrorKind::ReadRow);
    // `+120:foo` is literal content.
    assert_eq!(
        one_op("[a#0001]\nPUT 1.=1:\n+120:foo\n"),
        put(Loc::Range(1, 1), &["120:foo"])
    );
}

#[test]
fn invalid_ops_rejected() {
    for line in [
        "PUT 5.=3:",
        "PUT 0.=1:",
        "PUT <0:",
        "PUT foo:",
        "PUT",
        "PUT <5 @f:",
        "PUT >5* @f",
        "PUT 3.=4 @bad name",
        "PUT 3.=4 @",
        "CUT <5",
        "CUT >$",
        "CUT x",
        "MV",
        "MV  ",
        "PUT 99999999999.=99999999999:",
    ] {
        let p = parse(&format!("[a#0001]\n{line}\n+x\n"));
        let msgs: Vec<_> = p.errors.iter().map(|e| e.message.clone()).collect();
        assert_eq!(msgs, vec![generic(2, line.trim_end())], "{line}");
        assert_eq!(p.errors[0].kind, ParseErrorKind::Unexpected);
    }
}

#[test]
fn empty_gap_put_rejected() {
    assert_eq!(errors("[a#0001]\nPUT >5:\nCUT 1.=1\n"), vec![generic(2, "PUT >5:")]);
}

#[test]
fn colon_less_range_without_rows_rejected() {
    assert_eq!(errors("[a#0001]\nPUT 3.=4\nCUT 1.=1\n"), vec![generic(2, "PUT 3.=4")]);
    assert_eq!(errors("[a#0001]\nPUT 3*\n"), vec![generic(2, "PUT 3*")]);
}

#[test]
fn rows_after_non_body_op_rejected() {
    // One error; the following rows of the rejected op are swallowed.
    assert_eq!(
        errors("[a#0001]\nCUT 1.=2\n+x\n+y\nCUT 5.=5\n+z\n"),
        vec![generic(3, "+x"), generic(6, "+z")]
    );
    assert_eq!(errors("[a#0001]\n+x\n"), vec![generic(2, "+x")]);
}

#[test]
fn content_before_header_rejected() {
    assert_eq!(
        errors("PUT 1.=1:\n+x\n[a#0001]\nCUT 1.=1\n"),
        vec![generic(1, "PUT 1.=1:")]
    );
    let p = parse("PUT 1.=1:\n+x\n[a#0001]\nCUT 1.=1\n");
    assert_eq!(p.sections.len(), 1);
}

#[test]
fn section_without_ops_rejected() {
    assert_eq!(errors("[a#0001]\n[b#0002]\nCUT 1.=1\n"), vec![generic(2, "[b#0002]")]);
    assert_eq!(errors("[a#0001]\n"), vec![generic(2, "")]);
    assert_eq!(
        errors("*** Begin Patch\n[a#0001]\n*** End Patch\n"),
        vec![generic(3, "*** End Patch")]
    );
}

#[test]
fn empty_input_rejected() {
    assert_eq!(errors(""), vec![generic(1, "")]);
    assert_eq!(errors("\n\n"), vec![generic(3, "")]);
}

#[test]
fn invalid_header_rejected() {
    assert_eq!(
        errors("[#1234]\nCUT 1.=1\n[b#0002]\nCUT 1.=1\n"),
        vec![generic(1, "[#1234]")]
    );
}

#[test]
fn envelope_misuse_rejected() {
    assert_eq!(
        errors("*** Begin Patch\n[a#0001]\nCUT 1.=1\n*** Begin Patch\n"),
        vec![generic(4, "*** Begin Patch")]
    );
    assert_eq!(
        errors("[a#0001]\nCUT 1.=1\n*** End Patch\nCUT 2.=2\nCUT 3.=3\n"),
        vec![generic(4, "CUT 2.=2")]
    );
    // A second envelope is fine.
    let p =
        ok("*** Begin Patch\n[a#0001]\nCUT 1.=1\n*** End Patch\n*** Begin Patch\n[b#0001]\nCUT 1.=1\n*** End Patch\n");
    assert_eq!(p.sections.len(), 2);
}

#[test]
fn all_errors_reported_together() {
    let p = parse("[a#0001]\nPUT 3.=4:\n-x\n[b#0002]\nPUT 9.=1:\n+y\n[c#0003]\nPUT 1.=1:\n5:z\n");
    assert_eq!(p.errors.len(), 3);
    assert_eq!(p.sections.len(), 3);
}

#[test]
fn apply_patch_syntax_rejected() {
    let p = parse("*** Begin Patch\n*** Update File: a.rs\n@@\n-old\n+new\n*** End Patch\n");
    assert!(!p.is_ok());
    assert_eq!(p.errors[0].message, generic(2, "*** Update File: a.rs"));
}
