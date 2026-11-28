//! Property tests: the engine equals a naive reference applier, and remaps never touch changed lines.

mod common;

use common::Ws;
use mc_store::LineMap;
use proptest::prelude::*;

#[derive(Clone, Debug)]
enum ROp {
    Replace(u32, u32, Vec<String>),
    Delete(u32, u32),
    /// Insert after original line `g` (0 = head).
    Insert(u32, Vec<String>, Spell),
}

#[derive(Clone, Copy, Debug)]
enum Spell {
    After,
    Before,
    Eof,
}

/// Raw op seeds: (kind, x, y, rows).
type Seed = (u8, u32, u32, u8);

fn seeds() -> impl Strategy<Value = Vec<Seed>> {
    prop::collection::vec((0u8..5, 0u32..1000, 0u32..4, 0u8..4), 1..7)
}

/// Turn seeds into a non-overlapping op set over `n` lines. Bodies use fresh `n*` tokens.
fn build_ops(seeds: &[Seed], n: u32, fresh: &mut u32) -> Vec<ROp> {
    let mut ops: Vec<ROp> = Vec::new();
    let mut taken: Vec<(u32, u32)> = Vec::new();
    let mut body = |k: u8, min: u8| -> Vec<String> {
        (0..k.max(min))
            .map(|_| {
                *fresh += 1;
                format!("n{fresh}")
            })
            .collect()
    };
    for &(kind, x, y, rows) in seeds {
        let a = x % n + 1;
        let b = (a + y).min(n);
        match kind {
            0 | 1 => {
                if taken.iter().any(|&(s, e)| a <= e && s <= b) {
                    continue;
                }
                taken.push((a, b));
                if kind == 0 {
                    ops.push(ROp::Replace(a, b, body(rows, 0)));
                } else {
                    ops.push(ROp::Delete(a, b));
                }
            }
            2 => ops.push(ROp::Insert(a, body(rows, 1), Spell::After)),
            3 => ops.push(ROp::Insert(a - 1, body(rows, 1), Spell::Before)),
            _ => ops.push(ROp::Insert(n, body(rows, 1), Spell::Eof)),
        }
    }
    ops
}

fn patch_text(path: &str, tag: &str, ops: &[ROp]) -> String {
    let mut s = format!("[{path}#{tag}]\n");
    for op in ops {
        let rows = |s: &mut String, rows: &[String]| {
            for r in rows {
                s.push('+');
                s.push_str(r);
                s.push('\n');
            }
        };
        match op {
            ROp::Replace(a, b, body) if body.is_empty() => s.push_str(&format!("CUT {a}.={b}\n")),
            ROp::Replace(a, b, body) => {
                s.push_str(&format!("PUT {a}.={b}:\n"));
                rows(&mut s, body);
            }
            ROp::Delete(a, b) => s.push_str(&format!("CUT {a}.={b}\n")),
            ROp::Insert(g, body, spell) => {
                match spell {
                    Spell::After => s.push_str(&format!("PUT >{g}:\n")),
                    Spell::Before => s.push_str(&format!("PUT <{}:\n", g + 1)),
                    Spell::Eof => s.push_str("PUT >$:\n"),
                }
                rows(&mut s, body);
            }
        }
    }
    s
}

/// Naive reference: one slot per gap and per line, filled independently, then concatenated.
fn reference(lines: &[String], ops: &[ROp]) -> Vec<String> {
    let n = lines.len();
    let mut line_slot: Vec<Vec<String>> = lines.iter().map(|l| vec![l.clone()]).collect();
    let mut gap_slot: Vec<Vec<String>> = vec![Vec::new(); n + 1];
    let ranges: Vec<(u32, u32)> = ops
        .iter()
        .filter_map(|op| match op {
            ROp::Replace(a, b, _) | ROp::Delete(a, b) => Some((*a, *b)),
            ROp::Insert(..) => None,
        })
        .collect();
    for op in ops {
        match op {
            ROp::Replace(a, b, body) => {
                for l in *a..=*b {
                    line_slot[l as usize - 1].clear();
                }
                line_slot[*a as usize - 1] = body.clone();
            }
            ROp::Delete(a, b) => {
                for l in *a..=*b {
                    line_slot[l as usize - 1].clear();
                }
            }
            ROp::Insert(..) => {}
        }
    }
    for op in ops {
        if let ROp::Insert(g, body, _) = op {
            let mut g = *g;
            if let Some(&(_, b)) = ranges.iter().find(|&&(a, b)| a <= g && g < b) {
                g = b;
            }
            gap_slot[g as usize].extend(body.iter().cloned());
        }
    }
    let mut out = gap_slot[0].clone();
    for i in 0..n {
        out.extend(line_slot[i].iter().cloned());
        out.extend(gap_slot[i + 1].iter().cloned());
    }
    out
}

fn to_text(lines: &[String]) -> String {
    lines.iter().map(|l| format!("{l}\n")).collect()
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, ..ProptestConfig::default() })]

    #[test]
    fn engine_matches_the_reference_applier(n in 1u32..25, seeds in seeds()) {
        let lines: Vec<String> = (1..=n).map(|i| format!("o{i}")).collect();
        let mut fresh = 0;
        let ops = build_ops(&seeds, n, &mut fresh);
        prop_assume!(!ops.is_empty());
        let mut ws = Ws::new();
        ws.put("f.txt", &to_text(&lines));
        let tag = ws.read("f.txt");
        let out = ws.edit(&patch_text("f.txt", &tag.to_string(), &ops));
        prop_assert!(out.is_ok(), "{}\n--\n{}", patch_text("f.txt", &tag.to_string(), &ops), out.text);
        let expected = to_text(&reference(&lines, &ops));
        prop_assert_eq!(ws.get("f.txt"), expected);
        // The preview shows current lines with current numbering.
        let new_lines: Vec<String> = ws.get("f.txt").lines().map(str::to_owned).collect();
        for row in out.text.lines().skip(1) {
            if row == "…" || row == "Warnings:" { break; }
            let (num, text) = row.split_once(':').unwrap();
            let num: usize = num.parse().unwrap();
            prop_assert_eq!(&new_lines[num - 1], text);
        }
    }

    #[test]
    fn remaps_never_touch_changed_lines(
        n in 2u32..20,
        ext in prop::collection::vec((0u8..10, 0u8..3), 20),
        seeds in seeds(),
    ) {
        let v1: Vec<String> = (1..=n).map(|i| format!("o{i}")).collect();
        // External change: keep / delete / replace lines, insert fresh `e*` lines.
        let mut v2: Vec<String> = Vec::new();
        let mut e = 0;
        for (i, line) in v1.iter().enumerate() {
            let (roll, ins) = ext[i % ext.len()];
            for _ in 0..(if roll == 9 { ins } else { 0 }) {
                e += 1;
                v2.push(format!("e{e}"));
            }
            match roll {
                0 => {}
                1 => { e += 1; v2.push(format!("e{e}")); }
                _ => v2.push(line.clone()),
            }
        }
        prop_assume!(v2 != v1 && !v2.is_empty());
        let mut fresh = 0;
        let ops = build_ops(&seeds, n, &mut fresh);
        prop_assume!(!ops.is_empty());

        let mut ws = Ws::new();
        ws.put("f.txt", &to_text(&v1));
        let old = ws.read("f.txt");
        ws.put("f.txt", &to_text(&v2));
        let out = ws.edit(&patch_text("f.txt", &old.to_string(), &ops));
        let after: Vec<String> = ws.get("f.txt").lines().map(str::to_owned).collect();
        if !out.is_ok() {
            prop_assert_eq!(&after, &v2);
            prop_assert!(out.errors.iter().all(|x| x.kind.as_str() == "stale"), "{}", out.text);
            return Ok(());
        }
        // Every externally changed line survives, in order.
        let ext_lines = |v: &[String]| v.iter().filter(|l| l.starts_with('e')).cloned().collect::<Vec<_>>();
        prop_assert_eq!(ext_lines(&after), ext_lines(&v2));
        // And the result is the reference applied to v2 with every op moved through the line map.
        let map = LineMap::from_lines(&v1, &v2);
        let mapped: Vec<ROp> = ops
            .iter()
            .map(|op| match op {
                ROp::Replace(a, b, body) => ROp::Replace(map.map_line(*a).unwrap(), map.map_line(*b).unwrap(), body.clone()),
                ROp::Delete(a, b) => ROp::Delete(map.map_line(*a).unwrap(), map.map_line(*b).unwrap()),
                ROp::Insert(0, body, s) => ROp::Insert(0, body.clone(), *s),
                ROp::Insert(g, body, s) => ROp::Insert(map.map_line(*g).unwrap(), body.clone(), *s),
            })
            .collect();
        prop_assert_eq!(after, reference(&v2, &mapped));
    }
}
