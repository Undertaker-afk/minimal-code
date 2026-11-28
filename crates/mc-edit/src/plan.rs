//! Per-file application (§8.5): coalesce repeats, reject overlaps, place gap inserts, trim boundary echoes, then
//! one pass over the original lines. All coordinates are the current version's.

use std::collections::{BTreeMap, HashMap};

use mc_core::ErrorKind;
use mc_text::PreviewEdit;

use crate::resolve::{RKind, ROp, Source};
use crate::{EditError, FailKind, Recovery, messages};

#[derive(Clone, Debug)]
pub(crate) struct Plan {
    pub lines: Vec<String>,
    pub final_newline: bool,
    /// Changes in new numbering, for the compact preview.
    pub edits: Vec<PreviewEdit>,
    /// New-numbering spans of every body row (the model wrote or pasted them, so they count as seen).
    pub written: Vec<(u32, u32)>,
    /// `map[old - 1]` = new line number of a kept old line, `0` when it was removed or replaced.
    pub map: Vec<u32>,
    pub warnings: Vec<String>,
    pub recoveries: Vec<Recovery>,
    pub changed: bool,
}

/// `created`: the file does not exist yet (it gains a final newline).
pub(crate) fn plan(
    path: &str,
    old: &[String],
    final_newline: bool,
    created: bool,
    mut ops: Vec<ROp>,
    max_expanded: usize,
) -> Result<Plan, Vec<EditError>> {
    ops.sort_by_key(|op| op.order);
    let mut warnings = Vec::new();
    let mut recoveries = Vec::new();

    // Exactly repeated ranges coalesce to the later body.
    let mut by_range: HashMap<(u32, u32), usize> = HashMap::new();
    let mut dropped = vec![false; ops.len()];
    for (i, op) in ops.iter().enumerate() {
        let span = match &op.kind {
            RKind::Replace { a, b, .. } | RKind::Delete { a, b, .. } => (*a, *b),
            RKind::Insert { .. } => continue,
        };
        if let Some(prev) = by_range.insert(span, i) {
            dropped[prev] = true;
            warnings.push(messages::coalesced(&op.label));
            recoveries.push(Recovery::Coalesced);
        }
    }
    let mut ops: Vec<ROp> = ops
        .into_iter()
        .zip(dropped)
        .filter_map(|(op, d)| (!d).then_some(op))
        .collect();

    // Overlaps.
    let mut ranges: Vec<(u32, u32, usize)> = ops
        .iter()
        .enumerate()
        .filter_map(|(i, op)| match &op.kind {
            RKind::Replace { a, b, .. } | RKind::Delete { a, b, .. } => Some((*a, *b, i)),
            RKind::Insert { .. } => None,
        })
        .collect();
    ranges.sort_unstable();
    let mut errors = Vec::new();
    let mut reach: Option<(u32, usize)> = None;
    for &(a, b, i) in &ranges {
        if let Some((rb, ri)) = reach
            && a <= rb
        {
            let (first, second) = if ops[ri].order <= ops[i].order {
                (ri, i)
            } else {
                (i, ri)
            };
            errors.push(EditError::new(
                ErrorKind::Overlap,
                Some(path),
                messages::overlap(&ops[first].label, &ops[second].label),
            ));
        }
        if reach.is_none_or(|(rb, _)| b > rb) {
            reach = Some((b, i));
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }

    // A gap strictly inside a replaced/cut range lands after that range.
    for op in &mut ops {
        if let RKind::Insert { gap, .. } = &mut op.kind
            && let Some(&(_, b, _)) = ranges.iter().find(|&&(a, b, _)| a <= *gap && *gap < b)
        {
            *gap = b;
        }
    }

    let expanded: usize = ops
        .iter()
        .map(|op| match &op.kind {
            RKind::Replace { body, .. } | RKind::Insert { body, .. } => body.rows.len(),
            RKind::Delete { .. } => 0,
        })
        .sum();
    if expanded > max_expanded {
        return Err(vec![EditError::new(
            FailKind::TooLarge,
            Some(path),
            messages::too_large(path, expanded, max_expanded),
        )]);
    }

    // Boundary echo (§7.3.3 rule 8).
    let n = old.len() as u32;
    let covered = |l: u32| ranges.iter().any(|&(a, b, _)| a <= l && l <= b);
    for op in &mut ops {
        let RKind::Replace { a, b, body } = &mut op.kind else {
            continue;
        };
        if body.source != Source::Model || body.rows.is_empty() {
            continue;
        }
        let (aa, ab) = op.auth;
        if *a > 1 && !covered(*a - 1) {
            let nb = &old[*a as usize - 2];
            if let Some(w) = echo(&mut body.rows, nb, true) {
                let n_auth = aa.saturating_sub(1);
                push_echo(&mut warnings, &mut recoveries, w, n_auth, "above", aa, ab);
            }
        }
        if *b < n && !covered(*b + 1) {
            let nb = &old[*b as usize];
            if let Some(w) = echo(&mut body.rows, nb, false) {
                push_echo(&mut warnings, &mut recoveries, w, ab + 1, "below", aa, ab);
            }
        }
    }

    // One pass.
    let mut inserts: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    let mut starts: HashMap<u32, usize> = HashMap::new();
    for (i, op) in ops.iter().enumerate() {
        match &op.kind {
            RKind::Insert { gap, .. } => inserts.entry(*gap).or_default().push(i),
            RKind::Replace { a, .. } | RKind::Delete { a, .. } => {
                starts.insert(*a, i);
            }
        }
    }
    let mut bld = Builder {
        out: Vec::with_capacity(old.len() + expanded),
        edits: Vec::new(),
        written: Vec::new(),
        gained_newline: false,
    };
    let can_gain = !created && n > 0 && !final_newline;
    let mut map = vec![0u32; old.len()];
    bld.gap(&ops, inserts.get(&0), can_gain && n == 0);
    let mut i = 1u32;
    while i <= n {
        if let Some(&k) = starts.get(&i) {
            let (end, rows) = match &ops[k].kind {
                RKind::Replace { b, body, .. } => (*b, Some(&body.rows)),
                RKind::Delete { b, .. } => (*b, None),
                RKind::Insert { .. } => (i, None),
            };
            match rows {
                Some(rows) if !rows.is_empty() => bld.emit(rows),
                _ => bld.edits.push(PreviewEdit::Deleted {
                    following: bld.out.len() as u32 + 1,
                }),
            }
            bld.gap(&ops, inserts.get(&end), can_gain && end == n);
            i = end + 1;
            continue;
        }
        bld.out.push(old[i as usize - 1].clone());
        map[i as usize - 1] = bld.out.len() as u32;
        bld.gap(&ops, inserts.get(&i), can_gain && i == n);
        i += 1;
    }

    let final_nl = if bld.out.is_empty() {
        false
    } else if n == 0 || bld.gained_newline {
        true
    } else {
        final_newline
    };
    let changed = bld.out.as_slice() != old || final_nl != final_newline;
    Ok(Plan {
        lines: bld.out,
        final_newline: final_nl,
        edits: bld.edits,
        written: bld.written,
        map,
        warnings,
        recoveries,
        changed,
    })
}

enum Echo {
    Trimmed,
    Kept,
}

/// Trim an exact echo of `neighbour` from the body's first (`top`) or last row. Inexact echoes and echoes whose
/// trimming would empty the body are kept.
fn echo(rows: &mut Vec<String>, neighbour: &str, top: bool) -> Option<Echo> {
    if neighbour.trim().is_empty() {
        return None;
    }
    let row = if top { rows.first()? } else { rows.last()? };
    if row == neighbour {
        if rows.len() == 1 {
            return Some(Echo::Kept);
        }
        if top {
            rows.remove(0);
        } else {
            rows.pop();
        }
        Some(Echo::Trimmed)
    } else if row.trim() == neighbour.trim() {
        Some(Echo::Kept)
    } else {
        None
    }
}

fn push_echo(warnings: &mut Vec<String>, recoveries: &mut Vec<Recovery>, w: Echo, n: u32, side: &str, a: u32, b: u32) {
    match w {
        Echo::Trimmed => {
            warnings.push(if side == "above" {
                messages::echo_above(n, a, b)
            } else {
                messages::echo_below(n, a, b)
            });
            recoveries.push(Recovery::EchoTrimmed);
        }
        Echo::Kept => {
            warnings.push(messages::echo_kept(n, side, a, b));
            recoveries.push(Recovery::EchoKept);
        }
    }
}

struct Builder {
    out: Vec<String>,
    edits: Vec<PreviewEdit>,
    written: Vec<(u32, u32)>,
    gained_newline: bool,
}

impl Builder {
    fn emit(&mut self, rows: &[String]) {
        if rows.is_empty() {
            return;
        }
        let start = self.out.len() as u32 + 1;
        self.out.extend(rows.iter().cloned());
        let end = self.out.len() as u32;
        self.edits.push(PreviewEdit::Added { start, end });
        self.written.push((start, end));
    }

    /// Emit the inserts of one gap in authored order. `at_eof_gain`: this is the gap after the last line of a file
    /// lacking a final newline, so a trailing `+` row of the last insert becomes that newline (§7.3.3 rule 5).
    fn gap(&mut self, ops: &[ROp], idx: Option<&Vec<usize>>, at_eof_gain: bool) {
        let Some(idx) = idx else { return };
        for (j, &k) in idx.iter().enumerate() {
            let RKind::Insert { body, .. } = &ops[k].kind else {
                continue;
            };
            let mut rows = body.rows.as_slice();
            if at_eof_gain && j + 1 == idx.len() && rows.last().is_some_and(String::is_empty) {
                rows = &rows[..rows.len() - 1];
                self.gained_newline = true;
            }
            self.emit(rows);
        }
    }
}
