use mc_patch::{BodyRow, LinePatchParser, Op, OpHeader, PatchEvent, Range, parse_patch};

fn ranges(a: u32, b: u32) -> Range {
    Range::new(a, b)
}

#[test]
fn simple_put_emits_events() {
    let input = "[src/lib.rs#7C1E]\nPUT 1.=1:\n+hello\n";
    let mut p = LinePatchParser::new();
    let mut ev = Vec::new();
    ev.extend(p.feed(input));
    ev.extend(p.finish());
    assert!(ev.iter().any(
        |e| matches!(e, PatchEvent::SectionStart { path, tag: Some(t), .. } if path == "src/lib.rs" && t.0 == 0x7C1E)
    ));
    assert!(ev.iter().any(
        |e| matches!(e, PatchEvent::OpStart { op_header: OpHeader::Put { range, .. }, .. } if *range == ranges(1,1))
    ));
    assert!(
        ev.iter()
            .any(|e| matches!(e, PatchEvent::BodyRow { row: BodyRow::Add(s), .. } if s == "hello"))
    );
    assert!(ev.iter().any(|e| matches!(e, PatchEvent::OpEnd { .. })));
}

#[test]
fn parse_patch_collects_sections() {
    let input = "[a.rs#1111]\nCUT 1.=1\n[b.rs#2222]\nPUT 2.=3:\n+x\n+y\n";
    let (sections, events) = parse_patch(input);
    assert_eq!(sections.len(), 2);
    assert_eq!(sections[0].section.path, "a.rs");
    assert!(matches!(sections[0].ops[0], Op::Cut { range, .. } if range == ranges(1,1)));
    assert_eq!(sections[1].section.path, "b.rs");
    match &sections[1].ops[0] {
        Op::Put { range, rows, .. } => {
            assert_eq!(*range, ranges(2, 3));
            assert_eq!(rows.len(), 2);
        }
        other => panic!("{other:?}"),
    }
    assert!(!events.is_empty());
}

#[test]
fn lenient_range_spellings_normalize() {
    let cases = [
        "PUT 120-134:\n+x\n",
        "PUT 120..134:\n+x\n",
        "PUT 120:134:\n+x\n",
        "PUT 120,134:\n+x\n",
        "PUT 120 134:\n+x\n",
        "PUT 120:=134:\n+x\n",
    ];
    for body in cases {
        let input = format!("[f.rs#0001]\n{body}");
        let (sections, events) = parse_patch(&input);
        match &sections[0].ops[0] {
            Op::Put { range, .. } => assert_eq!(*range, ranges(120, 134), "{body}"),
            other => panic!("{body} => {other:?}"),
        }
        assert!(
            events.iter().any(|e| if let PatchEvent::Recovered { warning } = e {
                warning.message.contains("normalised")
            } else {
                false
            }),
            "{body}"
        );
    }
}

#[test]
fn cut_trailing_colon_normalizes() {
    let (sections, events) = parse_patch("[f.rs#0001]\nCUT 1.=3:\n");
    assert!(matches!(sections[0].ops[0], Op::Cut { range, .. } if range == ranges(1,3)));
    assert!(events.iter().any(|e| if let PatchEvent::Recovered { warning } = e {
        warning.message.contains("normalised")
    } else {
        false
    }));
}

#[test]
fn empty_put_becomes_cut() {
    let (sections, events) = parse_patch("[f.rs#0001]\nPUT 5.=7:\n[g.rs#0002]\nCUT 1.=1\n");
    assert!(events.iter().any(|e| if let PatchEvent::Recovered { warning } = e {
        warning.message.contains("empty PUT treated as CUT 5.=7")
    } else {
        false
    }));
    assert!(matches!(sections[0].ops[0], Op::Cut { range, .. } if range == ranges(5,7)));
}

#[test]
fn diff_rows_rejected() {
    let (_sections, events) = parse_patch("[f.rs#0001]\nPUT 1.=1:\n-old\n+new\n");
    assert!(events.iter().any(|e| if let PatchEvent::Error { error } = e {
        error.message.contains("body rows are final content only")
    } else {
        false
    }));
}

#[test]
fn read_rows_rejected() {
    let (_sections, events) = parse_patch("[f.rs#0001]\nPUT 1.=1:\n1: old\n+new\n");
    assert!(events.iter().any(|e| if let PatchEvent::Error { error } = e {
        error.message.contains("copied read row")
    } else {
        false
    }));
}

#[test]
fn auto_prefix_plain_rows() {
    let (sections, events) = parse_patch("[f.rs#0001]\nPUT 1.=2:\nhello\nworld\n");
    match &sections[0].ops[0] {
        Op::Put { rows, .. } => {
            assert_eq!(rows.len(), 2);
            assert!(matches!(&rows[0], BodyRow::Add(s) if s == "hello"));
        }
        other => panic!("{other:?}"),
    }
    assert!(events.iter().any(|e| if let PatchEvent::Recovered { warning } = e {
        warning.message.contains("auto-prefixed")
    } else {
        false
    }));
}

#[test]
fn fence_lines_stripped() {
    let input = "```text\n[f.rs#0001]\nPUT 1.=1:\n+hello\n```\n";
    let (sections, events) = parse_patch(input);
    assert_eq!(sections.len(), 1);
    assert!(events.iter().any(|e| if let PatchEvent::Recovered { warning } = e {
        warning.message.contains("stripped markdown fence")
    } else {
        false
    }));
}

#[test]
fn missing_put_header_error() {
    let (_sections, events) = parse_patch("[f.rs#0001]\n+hello\n");
    assert!(events.iter().any(|e| if let PatchEvent::Error { error } = e {
        error.message.contains("missing PUT header")
    } else {
        false
    }));
}

#[test]
fn streaming_chunks() {
    let input = "[f.rs#0001]\nPUT 1.=1:\n+hello\n";
    let mut p = LinePatchParser::new();
    let mut events = Vec::new();
    for chunk in input.as_bytes().chunks(3) {
        let s = std::str::from_utf8(chunk).unwrap();
        events.extend(p.feed(s));
    }
    events.extend(p.finish());
    assert!(events.iter().any(|e| matches!(e, PatchEvent::SectionStart { .. })));
    assert!(events.iter().any(|e| matches!(e, PatchEvent::OpEnd { .. })));
}
