//! Streaming: chunking invariance (§8.6 property tests) and the JSON `input` decoder.

use mc_patch::{
    JsonError, JsonInputDecoder, JsonPatchStream, Loc, Op, OpHeader, Parser, PatchBuilder, PatchEvent, parse,
    parse_events, parse_json,
};
use proptest::prelude::*;

/// Feed `input` split at the given byte positions (snapped to char boundaries).
fn streamed(input: &str, cuts: &[usize]) -> Vec<PatchEvent> {
    let mut points: Vec<usize> = cuts
        .iter()
        .map(|&c| {
            let mut c = c % (input.len() + 1);
            while !input.is_char_boundary(c) {
                c -= 1;
            }
            c
        })
        .collect();
    points.sort_unstable();
    let mut p = Parser::new();
    let mut events = Vec::new();
    let mut last = 0;
    for c in points {
        events.extend(p.feed(&input[last..c]));
        last = c;
    }
    events.extend(p.feed(&input[last..]));
    events.extend(p.finish());
    events
}

fn char_by_char(input: &str) -> Vec<PatchEvent> {
    let mut p = Parser::new();
    let mut events = Vec::new();
    for c in input.chars() {
        events.extend(p.feed(c.encode_utf8(&mut [0; 4])));
    }
    events.extend(p.finish());
    events
}

/// Encode `s` as a JSON string literal; `mode` picks among escape spellings per char.
fn json_string(s: &str, modes: &[u8]) -> String {
    let mut out = String::from("\"");
    for (i, c) in s.chars().enumerate() {
        let m = modes.get(i % modes.len().max(1)).copied().unwrap_or(0) % 3;
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' if m != 2 => out.push_str("\\n"),
            '\r' if m != 2 => out.push_str("\\r"),
            '\t' if m != 2 => out.push_str("\\t"),
            '/' if m == 1 => out.push_str("\\/"),
            c if (c as u32) < 0x20 || m == 2 => {
                let mut units = [0u16; 2];
                for u in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{:04x}", u));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn patch_line() -> impl Strategy<Value = String> {
    let text = "[ -~…é→\\t]{0,12}";
    prop_oneof![
        3 => text.prop_map(|t| format!("+{t}")),
        1 => text.prop_map(|t| t),
        1 => Just(String::new()),
        1 => Just("  ".to_string()),
        1 => (1u32..30, 0u32..5).prop_map(|(a, d)| format!("PUT {a}.={}:", a + d)),
        1 => (1u32..30).prop_map(|a| format!("PUT <{a}:")),
        1 => (1u32..30).prop_map(|a| format!("PUT >{a}")),
        1 => Just("PUT >$:".to_string()),
        1 => (1u32..30, 0u32..5).prop_map(|(a, d)| format!("CUT {a}.={}", a + d)),
        1 => (1u32..30).prop_map(|a| format!("CUT {a}* @r")),
        1 => (1u32..30).prop_map(|a| format!("PUT {a}*:")),
        1 => (1u32..30, 0u32..5).prop_map(|(a, d)| format!("PUT {a}-{}:", a + d)),
        1 => (1u32..30).prop_map(|a| format!("{a}:foo")),
        1 => Just("-old".to_string()),
        1 => Just(" ctx".to_string()),
        1 => Just("…".to_string()),
        1 => Just("REM".to_string()),
        1 => Just("MV b.rs".to_string()),
        1 => Just("```".to_string()),
        1 => Just("```patch".to_string()),
        1 => Just("*** Begin Patch".to_string()),
        1 => Just("*** End Patch".to_string()),
        2 => "[a-c]{1,3}".prop_map(|p| format!("[{p}.rs#7C1E]")),
        1 => Just("[./x.rs#abcd]".to_string()),
        1 => Just("[x.rs]".to_string()),
    ]
}

fn patch_text() -> impl Strategy<Value = String> {
    (prop::collection::vec(patch_line(), 0..24), any::<bool>(), any::<bool>()).prop_map(|(lines, crlf, final_nl)| {
        let nl = if crlf { "\r\n" } else { "\n" };
        let mut s = lines.join(nl);
        if final_nl {
            s.push_str(nl);
        }
        s
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn chunking_invariant(input in patch_text(), cuts in prop::collection::vec(any::<usize>(), 0..12)) {
        let one_shot = parse_events(&input);
        prop_assert_eq!(&streamed(&input, &cuts), &one_shot);
        prop_assert_eq!(&char_by_char(&input), &one_shot);
    }

    #[test]
    fn chunking_invariant_arbitrary_text(input in any::<String>(), cuts in prop::collection::vec(any::<usize>(), 0..8)) {
        prop_assert_eq!(streamed(&input, &cuts), parse_events(&input));
    }

    #[test]
    fn builder_matches_parse(input in patch_text()) {
        let mut b = PatchBuilder::new();
        b.extend(char_by_char(&input));
        prop_assert_eq!(b.finish(), parse(&input));
    }

    #[test]
    fn spans_are_in_bounds(input in patch_text()) {
        for ev in parse_events(&input) {
            let span = match &ev {
                PatchEvent::OpEnd { op } => op.span,
                PatchEvent::BodyRow { span, .. } | PatchEvent::OpStart { span, .. } => *span,
                PatchEvent::SectionStart { span, .. } => *span,
                PatchEvent::Recovered { warning } => warning.span,
                PatchEvent::Error { error } => error.span,
                PatchEvent::SectionEnd => continue,
            };
            prop_assert!(span.start_byte <= span.end_byte && span.end_byte <= input.len());
            prop_assert!(input.is_char_boundary(span.start_byte) && input.is_char_boundary(span.end_byte));
        }
    }

    #[test]
    fn json_decoder_round_trips(
        s in any::<String>(),
        modes in prop::collection::vec(any::<u8>(), 1..8),
        cuts in prop::collection::vec(any::<usize>(), 0..10),
    ) {
        let json = format!("{{\"input\": {}}}", json_string(&s, &modes));
        let mut points: Vec<usize> = cuts.iter().map(|&c| {
            let mut c = c % (json.len() + 1);
            while !json.is_char_boundary(c) { c -= 1; }
            c
        }).collect();
        points.sort_unstable();
        let mut d = JsonInputDecoder::new();
        let mut out = String::new();
        let mut last = 0;
        for c in points {
            out.push_str(&d.feed(&json[last..c]).unwrap());
            last = c;
        }
        out.push_str(&d.feed(&json[last..]).unwrap());
        d.finish().unwrap();
        prop_assert_eq!(out, s);
    }

    #[test]
    fn json_stream_matches_text_parse(input in patch_text(), modes in prop::collection::vec(any::<u8>(), 1..4)) {
        let json = format!("{{\"input\":{}}}", json_string(&input, &modes));
        let mut st = JsonPatchStream::new();
        let mut events = Vec::new();
        for c in json.chars() {
            events.extend(st.feed(c.encode_utf8(&mut [0; 4])).unwrap());
        }
        events.extend(st.finish().unwrap());
        prop_assert_eq!(st.decoded(), input.as_str());
        prop_assert_eq!(events, parse_events(&input));
    }
}

#[test]
fn op_start_precedes_body() {
    let mut p = Parser::new();
    let ev: Vec<_> = p.feed("[a.rs#7C1E]\nPUT 120.=134:\n+fir").collect();
    assert!(matches!(&ev[0], PatchEvent::SectionStart { path, .. } if path == "a.rs"));
    // The UI knows where the edit lands before any body arrives.
    assert_eq!(
        ev[1],
        PatchEvent::OpStart {
            op: OpHeader::Put {
                loc: Loc::Range(120, 134)
            },
            span: span_of(&ev[1])
        }
    );
    assert_eq!(ev.len(), 2);
    let ev: Vec<_> = p.feed("st\n").collect();
    assert!(matches!(&ev[0], PatchEvent::BodyRow { text, .. } if text == "first"));
    let ev: Vec<_> = p.finish().collect();
    assert!(
        matches!(&ev[0], PatchEvent::OpEnd { op } if op.node == Op::Put { loc: Loc::Range(120, 134), body: vec!["first".into()] })
    );
    assert_eq!(ev[1], PatchEvent::SectionEnd);
    assert_eq!(ev.len(), 2);
    // Further input after finish is ignored.
    assert_eq!(p.feed("CUT 1.=1\n").count(), 0);
}

fn span_of(ev: &PatchEvent) -> mc_patch::Span {
    match ev {
        PatchEvent::OpStart { span, .. } => *span,
        _ => panic!(),
    }
}

#[test]
fn empty_put_streams_put_then_cut() {
    let ev = parse_events("[a#0001]\nPUT 3.=4:\n");
    assert!(matches!(
        &ev[1],
        PatchEvent::OpStart {
            op: OpHeader::Put { .. },
            ..
        }
    ));
    assert!(matches!(&ev[2], PatchEvent::Recovered { warning } if warning.text == "empty PUT treated as CUT 3.=4"));
    assert!(matches!(&ev[3], PatchEvent::OpEnd { op } if matches!(op.node, Op::Cut { .. })));
}

#[test]
fn json_split_escapes() {
    let mut d = JsonInputDecoder::new();
    let mut out = String::new();
    for chunk in [
        "{\"inp",
        "ut\" : \"a\\",
        "nb\\u00",
        "e9 \\uD83D",
        "\\uDE00 \\",
        "\"q\\",
        "\\\"}",
    ] {
        out.push_str(&d.feed(chunk).unwrap());
    }
    d.finish().unwrap();
    assert_eq!(out, "a\nbé 😀 \"q\\");
}

#[test]
fn json_lone_surrogates_and_other_keys() {
    let mut d = JsonInputDecoder::new();
    let out = d
        .feed(r#"{"x": {"a": ["}", 1]}, "n": -1.5e3, "b": true, "input": "\uD83Dz\uDE00", "y": "s\"t"}"#)
        .unwrap();
    d.finish().unwrap();
    assert_eq!(out, "\u{FFFD}z\u{FFFD}");
}

#[test]
fn json_errors() {
    assert_eq!(
        JsonInputDecoder::new().feed("{\"input\": 5}"),
        Err(JsonError::InputNotString)
    );
    let mut d = JsonInputDecoder::new();
    d.feed("{\"other\": \"x\"}").unwrap();
    assert_eq!(d.finish(), Err(JsonError::MissingInput));
    let mut d = JsonInputDecoder::new();
    d.feed("{\"input\": \"abc").unwrap();
    assert_eq!(d.finish(), Err(JsonError::Incomplete));
    assert!(matches!(
        JsonInputDecoder::new().feed("[1]"),
        Err(JsonError::Syntax { offset: 0, .. })
    ));
    assert!(matches!(
        JsonInputDecoder::new().feed("{\"input\": \"\\q\"}"),
        Err(JsonError::Syntax { .. })
    ));
    assert_eq!(
        JsonInputDecoder::new().feed(r#"{"input":"a","input":"b"}"#),
        Err(JsonError::DuplicateInput)
    );
    let mut d = JsonInputDecoder::new();
    assert!(d.feed("{\"input\": \"a\"} x").is_err());
    // Sticky.
    assert!(d.feed("").is_err());
    assert!(d.finish().is_err());
}

#[test]
fn parse_json_one_shot() {
    let p = parse_json(r#"{"input": "[a.rs#7C1E]\nPUT 3.=3:\n+\tx\n"}"#).unwrap();
    assert!(p.is_ok());
    assert_eq!(
        p.sections[0].ops[0].node,
        Op::Put {
            loc: Loc::Range(3, 3),
            body: vec!["\tx".into()]
        }
    );
}
